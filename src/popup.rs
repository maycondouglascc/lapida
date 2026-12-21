//! A caixinha: janela layered que nunca rouba o foco, desenhada com Direct2D + DirectWrite
//! em alfa pré-multiplicado (`UpdateLayeredWindow`) para antialiasing perfeito, sombra dupla
//! e transições suaves entre estados (fidelidade pixel-perfect ao Figma + motion Emil Kowalski).

use std::cell::RefCell;
use std::sync::atomic::Ordering::Relaxed;
use std::time::Instant;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::RECT as COM_RECT;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::HDC as COM_HDC;
use windows_numerics::{Matrix3x2, Vector2};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::UI::HiDpi::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::hooks;

pub const WM_CLICKED: u32 = WM_APP + 20; // wparam = modo
const WM_MOUSELEAVE: u32 = 0x02A3;
const T_AUTOHIDE: usize = 1;
const T_FRAME: usize = 2;
const T_MESSAGE: usize = 3;

// Tokens visuais do Figma (`Lapida Pill` — contraste WCAG AAA >= 7,37:1)
const BG: u32 = rgb(0x1f, 0x1f, 0x22);
const HOVER: u32 = rgb(0x3a, 0x3a, 0x40);
const BORDER: u32 = rgb(0x3a, 0x3a, 0x40);
const FG: u32 = rgb(0xf7, 0xf7, 0xfa);
const DIM: u32 = rgb(0xd0, 0xd0, 0xd8);
const ACCENT: u32 = rgb(0xd2, 0xc6, 0xff);

// Geometria em DIPs (1 = 1/96 pol.) fiel a `Pill / Container` e `Pill / Mode Button`
const PILL_H: f32 = 34.0;
const PILL_R: f32 = 8.0;
const PILL_PAD: f32 = 4.0;
const BTN_H: f32 = 26.0;
const BTN_PAD_X: f32 = 11.0;
const BTN_GAP: f32 = 2.0;
const BTN_R: f32 = 4.0;
const KEY_GAP: f32 = 6.0;
const ICON_GAP: f32 = 5.0;
const SWAP_ICON_SZ: f32 = 13.0;
const BUSY_W: f32 = 38.0;
const MSG_PAD_X: f32 = 14.0;
const ANCHOR_GAP: f32 = 14.0;

// Margens transparentes da janela layered para acomodar a sombra dupla sem corte
const SHADOW_PAD_X: f32 = 28.0;
const SHADOW_PAD_TOP: f32 = 20.0;
const SHADOW_PAD_BOTTOM: f32 = 34.0;

// Tempos de animação (Emil Kowalski: < 300ms, ease-out forte, zero animação no atalho)
const OPEN_DUR: f32 = 0.16;
const CLOSE_DUR: f32 = 0.11;
const VIEW_DUR: f32 = 0.22;
const PRESS_TAU: f32 = 0.032;
const HOVER_TAU: f32 = 0.038;
const DOT_PERIOD: f32 = 0.9;
const DOT_STAGGER: f32 = 0.16;

const fn rgb(r: u8, g: u8, b: u8) -> u32 {
    r as u32 | (g as u32) << 8 | (b as u32) << 16
}

#[derive(Clone, Copy)]
struct Rgba(f32, f32, f32, f32);

impl Rgba {
    const fn from_colorref(c: u32, a: f32) -> Rgba {
        Rgba(
            (c & 0xff) as f32 / 255.0,
            ((c >> 8) & 0xff) as f32 / 255.0,
            ((c >> 16) & 0xff) as f32 / 255.0,
            a,
        )
    }
    fn d2d(self) -> D2D1_COLOR_F {
        D2D1_COLOR_F { r: self.0, g: self.1, b: self.2, a: self.3 }
    }
}

/// Curva `cubic-bezier(0.23, 1.0, 0.32, 1.0)` (ease-out forte, via Newton-Raphson).
fn ease_out(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t <= 0.0 || t >= 1.0 {
        return t;
    }
    const X1: f32 = 0.23;
    const X2: f32 = 0.32;
    let mut u = t;
    for _ in 0..6 {
        let inv = 1.0 - u;
        let x = 3.0 * inv * inv * u * X1 + 3.0 * inv * u * u * X2 + u * u * u;
        let dx = 3.0 * inv * inv * X1 + 6.0 * inv * u * (X2 - X1) + 3.0 * u * u * (1.0 - X2);
        if dx.abs() < 1e-5 {
            break;
        }
        u = (u - (x - t) / dx).clamp(0.0, 1.0);
    }
    let inv = 1.0 - u;
    3.0 * inv * inv * u * 1.0 + 3.0 * inv * u * u * 1.0 + u * u * u
}

/// Mola amortecida contínua e interrompível (preserva velocidade ao mudar alvo).
#[derive(Clone, Copy)]
struct Spring {
    pos: f32,
    vel: f32,
    target: f32,
}

impl Spring {
    const fn settled(v: f32) -> Self {
        Self { pos: v, vel: 0.0, target: v }
    }
    fn snap(&mut self, v: f32) {
        self.pos = v;
        self.vel = 0.0;
        self.target = v;
    }
    /// Avança com sub-passos fixos para estabilidade em qualquer frame rate.
    fn step(&mut self, dt: f32, omega: f32, zeta: f32) -> bool {
        let max_step = 0.004;
        let mut rem = dt.clamp(0.0, 0.05);
        while rem > 0.0 {
            let h = rem.min(max_step);
            let acc = omega * omega * (self.target - self.pos) - 2.0 * zeta * omega * self.vel;
            self.vel += acc * h;
            self.pos += self.vel * h;
            rem -= h;
        }
        if (self.target - self.pos).abs() < 0.08 && self.vel.abs() < 0.5 {
            self.pos = self.target;
            self.vel = 0.0;
            false
        } else {
            true
        }
    }
}

#[derive(Clone, PartialEq)]
enum View {
    Menu { keyboard: bool },
    Busy,
    Message(String),
}

#[derive(Clone, Copy)]
struct Btn {
    x: f32, // relativo à esquerda da pílula em DIPs
    w: f32,
    key_w: f32,
    has_swap: bool,
    left_w: f32,
    right_w: f32,
}

#[derive(Clone, Copy, PartialEq)]
enum Phase {
    Hidden,
    Opening,
    Open,
    Closing,
}

struct D2d {
    d2d: ID2D1Factory,
    dw: IDWriteFactory,
    fmt: IDWriteTextFormat,
    stroke_round: ID2D1StrokeStyle,
    target: Option<ID2D1DCRenderTarget>,
    brush: Option<ID2D1SolidColorBrush>,
    memdc: HDC,
    bmp: HBITMAP,
    old_bmp: HGDIOBJ,
    size: (i32, i32),
}

impl D2d {
    fn new() -> Option<Self> {
        unsafe {
            let d2d: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None).ok()?;
            let dw: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).ok()?;
            let family = if has_font(&dw, w!("Inter")) {
                w!("Inter")
            } else if has_font(&dw, w!("Segoe UI Variable Text")) {
                w!("Segoe UI Variable Text")
            } else {
                w!("Segoe UI")
            };
            let fmt = dw
                .CreateTextFormat(
                    family,
                    None,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    13.0,
                    w!("pt-BR"),
                )
                .ok()?;
            let _ = fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
            let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            let props = D2D1_STROKE_STYLE_PROPERTIES {
                startCap: D2D1_CAP_STYLE_ROUND,
                endCap: D2D1_CAP_STYLE_ROUND,
                dashCap: D2D1_CAP_STYLE_ROUND,
                lineJoin: D2D1_LINE_JOIN_ROUND,
                miterLimit: 10.0,
                dashStyle: D2D1_DASH_STYLE_SOLID,
                dashOffset: 0.0,
            };
            let stroke_round = d2d.CreateStrokeStyle(&props, None).ok()?;
            Some(D2d {
                d2d,
                dw,
                fmt,
                stroke_round,
                target: None,
                brush: None,
                memdc: std::ptr::null_mut(),
                bmp: std::ptr::null_mut(),
                old_bmp: std::ptr::null_mut(),
                size: (0, 0),
            })
        }
    }

    fn free_surface(&mut self) {
        unsafe {
            if !self.memdc.is_null() {
                SelectObject(self.memdc, self.old_bmp);
                DeleteObject(self.bmp);
                DeleteDC(self.memdc);
                self.memdc = std::ptr::null_mut();
                self.bmp = std::ptr::null_mut();
                self.old_bmp = std::ptr::null_mut();
            }
            self.size = (0, 0);
        }
    }

    fn ensure(&mut self, w: i32, h: i32) -> bool {
        let w = w.max(1);
        let h = h.max(1);
        unsafe {
            if self.size != (w, h) || self.memdc.is_null() {
                self.free_surface();
                let screen = GetDC(std::ptr::null_mut());
                let memdc = CreateCompatibleDC(screen);
                let mut bi: BITMAPINFO = std::mem::zeroed();
                bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
                bi.bmiHeader.biWidth = w;
                bi.bmiHeader.biHeight = -h; // top-down
                bi.bmiHeader.biPlanes = 1;
                bi.bmiHeader.biBitCount = 32;
                bi.bmiHeader.biCompression = BI_RGB;
                let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
                let bmp = CreateDIBSection(screen, &bi, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
                ReleaseDC(std::ptr::null_mut(), screen);
                if memdc.is_null() || bmp.is_null() {
                    if !bmp.is_null() {
                        DeleteObject(bmp);
                    }
                    if !memdc.is_null() {
                        DeleteDC(memdc);
                    }
                    return false;
                }
                let old_bmp = SelectObject(memdc, bmp);
                self.memdc = memdc;
                self.bmp = bmp;
                self.old_bmp = old_bmp;
                self.size = (w, h);
            }
            if self.target.is_none() {
                let props = D2D1_RENDER_TARGET_PROPERTIES {
                    r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                    pixelFormat: D2D1_PIXEL_FORMAT {
                        format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                    },
                    dpiX: 0.0,
                    dpiY: 0.0,
                    usage: D2D1_RENDER_TARGET_USAGE_NONE,
                    minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
                };
                let Ok(t) = self.d2d.CreateDCRenderTarget(&props) else { return false };
                let Ok(b) = t.CreateSolidColorBrush(&Rgba(0.0, 0.0, 0.0, 1.0).d2d(), None) else { return false };
                // Superfície com alfa pré-multiplicado: GRAYSCALE evita halo colorido do ClearType.
                t.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
                t.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                self.target = Some(t);
                self.brush = Some(b);
            }
            true
        }
    }

    fn measure(&self, s: &str) -> f32 {
        if s.is_empty() {
            return 0.0;
        }
        unsafe {
            let wide: Vec<u16> = s.encode_utf16().collect();
            let _ = self.fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
            let Ok(layout) = self.dw.CreateTextLayout(&wide, &self.fmt, 4096.0, 64.0) else {
                return 0.0;
            };
            let mut m = DWRITE_TEXT_METRICS::default();
            let _ = layout.GetMetrics(&mut m);
            m.widthIncludingTrailingWhitespace
        }
    }
}

impl Drop for D2d {
    fn drop(&mut self) {
        self.free_surface();
    }
}

fn has_font(dw: &IDWriteFactory, name: PCWSTR) -> bool {
    unsafe {
        let mut coll: Option<IDWriteFontCollection> = None;
        if dw.GetSystemFontCollection(&mut coll, false).is_err() {
            return false;
        }
        let Some(coll) = coll else { return false };
        let (mut idx, mut exists) = (0u32, windows::core::BOOL(0));
        coll.FindFamilyName(name, &mut idx, &mut exists).is_ok() && exists.as_bool()
    }
}

struct Popup {
    hwnd: HWND,
    d2d: Option<D2d>,
    labels: Vec<String>,
    buttons: Vec<Btn>,
    menu_w: f32,
    view: View,
    prev_view: Option<View>,
    prev_buttons: Vec<Btn>,
    view_t: f32,
    phase: Phase,
    open_t: f32,
    close_t: f32,
    below_anchor: bool,
    reduced_motion: bool,
    dpi: u32,
    anchor_cx: f32,  // centro X desejado na tela (pixels)
    pill_top_px: f32, // topo da pílula na tela (pixels)
    win_w_px: i32,
    win_h_px: i32,
    win_x_px: i32,
    win_y_px: i32,
    pill_w: Spring,
    hover: Option<usize>,
    hover_alpha: f32,
    hover_x: Spring,
    hover_w: Spring,
    pressed: Option<usize>,
    press_t: f32,
    tracking: bool,
    last_frame: Instant,
    busy_t: f32,
    work_w_dip: f32,
    frame_active: bool,
}

thread_local! {
    static P: RefCell<Option<Popup>> = const { RefCell::new(None) };
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn reduced_motion() -> bool {
    unsafe {
        let mut on: i32 = 1;
        SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, &mut on as *mut i32 as *mut _, 0);
        on == 0
    }
}

fn work_area(pt: POINT) -> (RECT, u32) {
    unsafe {
        let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        GetMonitorInfoW(mon, &mut mi);
        let (mut dx, mut dy) = (96u32, 96u32);
        GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
        (mi.rcWork, dx.max(96))
    }
}

pub fn create(labels: Vec<String>) {
    unsafe {
        let hinst = windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(std::ptr::null());
        let class = wide("LapidaPopup");
        let wc = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(wndproc),
            hInstance: hinst,
            hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
            lpszClassName: class.as_ptr(),
            ..std::mem::zeroed()
        };
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED,
            class.as_ptr(),
            wide("Lapida").as_ptr(),
            WS_POPUP,
            0, 0, 10, 10,
            std::ptr::null_mut(), std::ptr::null_mut(), hinst, std::ptr::null(),
        );
        hooks::MODE_COUNT.store(labels.len() as i32, Relaxed);
        hooks::POPUP_HWND.store(hwnd as isize, Relaxed);
        P.set(Some(Popup {
            hwnd,
            d2d: D2d::new(),
            labels,
            buttons: vec![],
            menu_w: 200.0,
            view: View::Menu { keyboard: false },
            prev_view: None,
            prev_buttons: vec![],
            view_t: 1.0,
            phase: Phase::Hidden,
            open_t: 0.0,
            close_t: 0.0,
            below_anchor: false,
            reduced_motion: false,
            dpi: 96,
            anchor_cx: 0.0,
            pill_top_px: 0.0,
            win_w_px: 10,
            win_h_px: 10,
            win_x_px: 0,
            win_y_px: 0,
            pill_w: Spring::settled(200.0),
            hover: None,
            hover_alpha: 0.0,
            hover_x: Spring::settled(0.0),
            hover_w: Spring::settled(0.0),
            pressed: None,
            press_t: 0.0,
            tracking: false,
            last_frame: Instant::now(),
            busy_t: 0.0,
            work_w_dip: 1920.0,
            frame_active: false,
        }));
    }
}

/// Troca os rótulos dos modos (a tela de configuração salvou modos novos).
pub fn set_labels(labels: Vec<String>) {
    hooks::MODE_COUNT.store(labels.len() as i32, Relaxed);
    with(|p| {
        p.labels = labels;
        p.hover = None;
        p.hover_alpha = 0.0;
        p.pressed = None;
    });
}

fn with<R>(f: impl FnOnce(&mut Popup) -> R) -> R {
    P.with_borrow_mut(|p| f(p.as_mut().expect("popup::create")))
}

fn scale(p: &Popup) -> f32 {
    p.dpi as f32 / 96.0
}

fn measure_menu(p: &mut Popup, keyboard: bool) -> (Vec<Btn>, f32) {
    let mut btns = Vec::with_capacity(p.labels.len());
    let mut x = PILL_PAD;
    let d2d = p.d2d.as_ref();
    let meas = |s: &str| d2d.map(|d| d.measure(s)).unwrap_or(s.len() as f32 * 7.0);
    for (i, label) in p.labels.iter().enumerate() {
        let key_w = if keyboard { meas(&(i + 1).to_string()).ceil() } else { 0.0 };
        let (has_swap, left_w, right_w) = if let Some((l, r)) = label.split_once('⇄') {
            (true, meas(l.trim()).ceil(), meas(r.trim()).ceil())
        } else {
            (false, meas(label).ceil(), 0.0)
        };
        let inner_w = if has_swap {
            left_w + ICON_GAP + SWAP_ICON_SZ + ICON_GAP + right_w
        } else {
            left_w
        };
        let key_part = if keyboard { key_w + KEY_GAP } else { 0.0 };
        let w = BTN_PAD_X + key_part + inner_w + BTN_PAD_X;
        btns.push(Btn { x, w, key_w, has_swap, left_w, right_w });
        x += w + BTN_GAP;
    }
    let total = (if btns.is_empty() { 48.0 } else { x - BTN_GAP + PILL_PAD }).ceil();
    (btns, total)
}

fn view_target_width(p: &Popup, view: &View) -> f32 {
    match view {
        View::Menu { .. } => p.menu_w,
        View::Busy => BUSY_W,
        View::Message(m) => {
            let tw = p.d2d.as_ref().map(|d| d.measure(m)).unwrap_or(m.len() as f32 * 7.0).ceil();
            (tw + MSG_PAD_X * 2.0).clamp(64.0, (p.work_w_dip - 16.0).max(64.0))
        }
    }
}

fn start_frame_timer(p: &mut Popup) {
    if !p.frame_active {
        p.frame_active = true;
        p.last_frame = Instant::now();
        unsafe { SetTimer(p.hwnd, T_FRAME, 16, None) };
    }
}

fn stop_frame_timer(p: &mut Popup) {
    if p.frame_active {
        p.frame_active = false;
        unsafe { KillTimer(p.hwnd, T_FRAME) };
    }
}

fn transition_to(p: &mut Popup, next: View) {
    let old = std::mem::replace(&mut p.view, next.clone());
    p.prev_view = Some(old);
    p.prev_buttons = p.buttons.clone();
    p.view_t = 0.0;
    if matches!(next, View::Busy) {
        p.busy_t = 0.0;
    }
    p.hover = None;
    p.pressed = None;
    p.pill_w.target = view_target_width(p, &next);
    start_frame_timer(p);
    render_and_present(p);
}

pub fn is_visible() -> bool {
    hooks::VISIBLE.load(Relaxed)
}

pub fn show(anchor: POINT, keyboard: bool) {
    hooks::KEYBOARD_MODE.store(keyboard, Relaxed);
    with(|p| unsafe {
        let (work, dpi) = work_area(anchor);
        p.dpi = dpi;
        p.reduced_motion = reduced_motion();
        let sc = scale(p);
        p.work_w_dip = (work.right - work.left) as f32 / sc;

        let (btns, menu_w) = measure_menu(p, keyboard);
        p.buttons = btns;
        p.menu_w = menu_w;
        p.view = View::Menu { keyboard };
        p.prev_view = None;
        p.prev_buttons.clear();
        p.view_t = 1.0;
        p.hover = None;
        p.hover_alpha = 0.0;
        p.pressed = None;
        p.press_t = 0.0;
        p.pill_w.snap(menu_w);

        // Posiciona a janela layered grande o bastante para acomodar o menu e a sombra.
        let win_w_dip = menu_w + SHADOW_PAD_X * 2.0;
        let win_h_dip = PILL_H + SHADOW_PAD_TOP + SHADOW_PAD_BOTTOM;
        let win_w = (win_w_dip * sc).ceil() as i32;
        let win_h = (win_h_dip * sc).ceil() as i32;

        let pill_w_px = (menu_w * sc).round() as i32;
        let pill_h_px = (PILL_H * sc).round() as i32;
        let gap_px = (ANCHOR_GAP * sc).round() as i32;

        let mut pill_x = anchor.x - pill_w_px / 2;
        let mut pill_y = anchor.y - pill_h_px - gap_px;
        p.below_anchor = false;
        if pill_y < work.top + 4 {
            pill_y = anchor.y + (24.0 * sc).round() as i32;
            p.below_anchor = true;
        }
        pill_x = pill_x.clamp(work.left + 4, (work.right - pill_w_px - 4).max(work.left));
        pill_y = pill_y.clamp(work.top + 4, (work.bottom - pill_h_px - 4).max(work.top));

        p.anchor_cx = pill_x as f32 + pill_w_px as f32 / 2.0;
        p.pill_top_px = pill_y as f32;
        p.win_w_px = win_w;
        p.win_h_px = win_h;
        p.win_x_px = (p.anchor_cx - win_w as f32 / 2.0).round() as i32;
        p.win_y_px = pill_y - (SHADOW_PAD_TOP * sc).round() as i32;

        // Regra de Emil: ações disparadas por teclado abrem instantaneamente (sem animação).
        if keyboard {
            p.phase = Phase::Open;
            p.open_t = 1.0;
            p.close_t = 0.0;
        } else {
            p.phase = Phase::Opening;
            p.open_t = 0.0;
            p.close_t = 0.0;
        }
        p.last_frame = Instant::now();

        hooks::VISIBLE.store(true, Relaxed);
        KillTimer(p.hwnd, T_MESSAGE);
        SetTimer(p.hwnd, T_AUTOHIDE, if keyboard { 8000 } else { 4000 }, None);

        render_and_present(p);
        ShowWindow(p.hwnd, SW_SHOWNOACTIVATE);
        SetWindowPos(p.hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        if p.phase == Phase::Opening {
            start_frame_timer(p);
        } else {
            stop_frame_timer(p);
        }
    });
}

pub fn hide() {
    with(|p| unsafe {
        hooks::VISIBLE.store(false, Relaxed);
        hooks::KEYBOARD_MODE.store(false, Relaxed);
        KillTimer(p.hwnd, T_AUTOHIDE);
        KillTimer(p.hwnd, T_MESSAGE);
        if p.phase == Phase::Hidden || p.phase == Phase::Closing {
            return;
        }
        p.hover = None;
        p.pressed = None;
        p.phase = Phase::Closing;
        p.close_t = 0.0;
        start_frame_timer(p);
        render_and_present(p);
    });
}

pub fn set_busy() {
    with(|p| unsafe {
        hooks::KEYBOARD_MODE.store(false, Relaxed);
        KillTimer(p.hwnd, T_AUTOHIDE);
        KillTimer(p.hwnd, T_MESSAGE);
        if p.phase == Phase::Closing {
            p.phase = Phase::Opening;
            p.open_t = 0.4;
        }
        transition_to(p, View::Busy);
    });
}

pub fn message(text: &str, ms: u32) {
    if !is_visible() {
        return;
    }
    with(|p| unsafe {
        KillTimer(p.hwnd, T_AUTOHIDE);
        transition_to(p, View::Message(text.to_string()));
        SetTimer(p.hwnd, T_MESSAGE, ms, None);
    });
}

fn update_hooks_rect(p: &Popup, cur_w_dip: f32) {
    if p.phase == Phase::Closing || p.phase == Phase::Hidden {
        return;
    }
    let sc = scale(p);
    let w_px = (cur_w_dip * sc).round();
    let h_px = (PILL_H * sc).round();
    let x0 = (p.anchor_cx - w_px / 2.0).round() as i32;
    let y0 = p.pill_top_px.round() as i32;
    for (a, v) in hooks::RECT.iter().zip([x0, y0, x0 + w_px as i32, y0 + h_px as i32]) {
        a.store(v, Relaxed);
    }
}

fn draw_swap_icon(
    t: &ID2D1DCRenderTarget,
    brush: &ID2D1SolidColorBrush,
    stroke: &ID2D1StrokeStyle,
    x: f32,
    y: f32,
    size: f32,
    color: Rgba,
) {
    // Coordenadas exatas do SVG `Icon / Swap Arrows` do Figma (viewBox 14x14).
    let s = size / 14.0;
    let sw = 1.4 * s;
    let pt = |px: f32, py: f32| Vector2 { x: x + px * s, y: y + py * s };
    unsafe {
        brush.SetColor(&color.d2d());
        // Seta superior (esquerda → direita)
        t.DrawLine(pt(2.0, 5.0), pt(12.0, 5.0), brush, sw, stroke);
        t.DrawLine(pt(12.0, 5.0), pt(9.5, 2.5), brush, sw, stroke);
        t.DrawLine(pt(12.0, 5.0), pt(9.5, 7.5), brush, sw, stroke);
        // Seta inferior (direita → esquerda)
        t.DrawLine(pt(12.0, 9.5), pt(2.0, 9.5), brush, sw, stroke);
        t.DrawLine(pt(2.0, 9.5), pt(4.5, 7.0), brush, sw, stroke);
        t.DrawLine(pt(2.0, 9.5), pt(4.5, 12.0), brush, sw, stroke);
    }
}

fn draw_dual_shadow(t: &ID2D1DCRenderTarget, brush: &ID2D1SolidColorBrush, x: f32, y: f32, w: f32, h: f32, master_a: f32) {
    // Sombra dupla fiel a `Pill/Shadow`:
    //   Ambient:  offset (0, 6), blur 20, alpha 0.42
    //   Contact:  offset (0, 2), blur  6, alpha 0.30
    let draw_layer = |dy: f32, blur: f32, base_a: f32, steps: usize| {
        let mut weights = vec![0.0f32; steps];
        let mut sum = 0.0f32;
        for (i, wgt) in weights.iter_mut().enumerate() {
            let f = (i + 1) as f32 / steps as f32; // 0..1 (maior = mais externo)
            let g = (-2.6 * f * f).exp();
            *wgt = g;
            sum += g;
        }
        unsafe {
            for (i, wgt) in weights.iter().enumerate() {
                let expand = blur * ((i + 1) as f32 / steps as f32);
                let a = base_a * (*wgt / sum) * master_a;
                if a < 0.002 {
                    continue;
                }
                brush.SetColor(&Rgba(0.0, 0.0, 0.0, a).d2d());
                let rr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: x - expand,
                        top: y + dy - expand,
                        right: x + w + expand,
                        bottom: y + h + dy + expand,
                    },
                    radiusX: PILL_R + expand * 0.6,
                    radiusY: PILL_R + expand * 0.6,
                };
                t.FillRoundedRectangle(&rr, brush);
            }
        }
    };
    draw_layer(6.0, 15.0, 0.42, 14);
    draw_layer(2.0, 5.0, 0.30, 6);
}

fn draw_text_line(
    t: &ID2D1DCRenderTarget,
    fmt: &IDWriteTextFormat,
    brush: &ID2D1SolidColorBrush,
    s: &str,
    rect: D2D_RECT_F,
    align: DWRITE_TEXT_ALIGNMENT,
    color: Rgba,
) {
    if s.is_empty() || color.3 <= 0.002 {
        return;
    }
    unsafe {
        let wide: Vec<u16> = s.encode_utf16().collect();
        let _ = fmt.SetTextAlignment(align);
        brush.SetColor(&color.d2d());
        t.DrawText(
            &wide,
            fmt,
            &rect,
            brush,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
            DWRITE_MEASURING_MODE_NATURAL,
        );
    }
}

fn draw_view(
    t: &ID2D1DCRenderTarget,
    fmt: &IDWriteTextFormat,
    brush: &ID2D1SolidColorBrush,
    stroke: &ID2D1StrokeStyle,
    view: &View,
    labels: &[String],
    btns: &[Btn],
    pill_x: f32,
    pill_y: f32,
    pill_w: f32,
    view_alpha: f32,
    view_scale: f32,
    base_xf: Matrix3x2,
    hover_alpha: f32,
    hover_x: f32,
    hover_w: f32,
    pressed: Option<usize>,
    press_t: f32,
    busy_t: f32,
    reduced: bool,
) {
    if view_alpha <= 0.003 {
        return;
    }
    let cx = pill_x + pill_w / 2.0;
    let cy = pill_y + PILL_H / 2.0;
    let v_xf = if !reduced && (view_scale - 1.0).abs() > 0.001 {
        Matrix3x2::scale_around(view_scale, view_scale, Vector2 { x: cx, y: cy }) * base_xf
    } else {
        base_xf
    };
    unsafe { t.SetTransform(&v_xf) };

    match view {
        View::Menu { keyboard } => {
            // Desloca o menu se a pílula estiver no meio do morph de largura.
            let menu_w = btns.last().map(|b| b.x + b.w + PILL_PAD).unwrap_or(pill_w);
            let ox = pill_x + (pill_w - menu_w) / 2.0;
            let by = pill_y + PILL_PAD;

            // Destaque único deslizante de hover (#3A3A40)
            if hover_alpha > 0.005 && hover_w > 1.0 {
                let mut h_scale = 1.0;
                if let Some(pi) = pressed {
                    if let Some(pb) = btns.get(pi) {
                        if (pb.x - hover_x).abs() < 2.0 {
                            h_scale = 1.0 - 0.03 * press_t;
                        }
                    }
                }
                let hx = ox + hover_x;
                let hcx = hx + hover_w / 2.0;
                let hcy = by + BTN_H / 2.0;
                if !reduced && (h_scale - 1.0).abs() > 0.001 {
                    unsafe { t.SetTransform(&(Matrix3x2::scale_around(h_scale, h_scale, Vector2 { x: hcx, y: hcy }) * v_xf)) };
                }
                let rr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F { left: hx, top: by, right: hx + hover_w, bottom: by + BTN_H },
                    radiusX: BTN_R,
                    radiusY: BTN_R,
                };
                unsafe {
                    brush.SetColor(&Rgba::from_colorref(HOVER, hover_alpha * view_alpha).d2d());
                    t.FillRoundedRectangle(&rr, brush);
                }
                unsafe { t.SetTransform(&v_xf) };
            }

            let fg = Rgba::from_colorref(FG, view_alpha);
            let dim = Rgba::from_colorref(DIM, view_alpha);

            for (i, (btn, label)) in btns.iter().zip(labels.iter()).enumerate() {
                let bx = ox + btn.x;
                let is_pressed = pressed == Some(i) && press_t > 0.001;
                if is_pressed && !reduced {
                    let bs = 1.0 - 0.03 * press_t;
                    let bcx = bx + btn.w / 2.0;
                    let bcy = by + BTN_H / 2.0;
                    unsafe { t.SetTransform(&(Matrix3x2::scale_around(bs, bs, Vector2 { x: bcx, y: bcy }) * v_xf)) };
                }

                let mut tx = bx + BTN_PAD_X;
                if *keyboard {
                    let digit = (i + 1).to_string();
                    draw_text_line(
                        t,
                        fmt,
                        brush,
                        &digit,
                        D2D_RECT_F { left: tx, top: by, right: tx + btn.key_w + 2.0, bottom: by + BTN_H },
                        DWRITE_TEXT_ALIGNMENT_LEADING,
                        dim,
                    );
                    tx += btn.key_w + KEY_GAP;
                }

                if btn.has_swap {
                    if let Some((l, r)) = label.split_once('⇄') {
                        draw_text_line(
                            t,
                            fmt,
                            brush,
                            l.trim(),
                            D2D_RECT_F { left: tx, top: by, right: tx + btn.left_w + 2.0, bottom: by + BTN_H },
                            DWRITE_TEXT_ALIGNMENT_LEADING,
                            fg,
                        );
                        tx += btn.left_w + ICON_GAP;
                        draw_swap_icon(t, brush, stroke, tx, by + (BTN_H - SWAP_ICON_SZ) / 2.0, SWAP_ICON_SZ, fg);
                        tx += SWAP_ICON_SZ + ICON_GAP;
                        draw_text_line(
                            t,
                            fmt,
                            brush,
                            r.trim(),
                            D2D_RECT_F { left: tx, top: by, right: tx + btn.right_w + 2.0, bottom: by + BTN_H },
                            DWRITE_TEXT_ALIGNMENT_LEADING,
                            fg,
                        );
                    }
                } else {
                    draw_text_line(
                        t,
                        fmt,
                        brush,
                        label,
                        D2D_RECT_F { left: tx, top: by, right: tx + btn.left_w + 4.0, bottom: by + BTN_H },
                        DWRITE_TEXT_ALIGNMENT_LEADING,
                        fg,
                    );
                }

                if is_pressed && !reduced {
                    unsafe { t.SetTransform(&v_xf) };
                }
            }
        }
        View::Busy => {
            // Loader minimalista: 3 pontos em ACCENT (#D2C6FF) com pulso escalonado a 60fps.
            const SPACING: f32 = 7.0;
            for k in 0..3 {
                let phase = ((busy_t - k as f32 * DOT_STAGGER) / DOT_PERIOD) * std::f32::consts::TAU;
                let wave = (phase.sin() * 0.5 + 0.5).powf(1.4);
                let dx = cx + (k as f32 - 1.0) * SPACING;
                let dy = if reduced { cy } else { cy - 2.0 * wave };
                let r = if reduced { 1.85 } else { 1.65 + 0.35 * wave };
                let a = (0.35 + 0.65 * wave) * view_alpha;
                unsafe {
                    brush.SetColor(&Rgba::from_colorref(ACCENT, a).d2d());
                    let e = D2D1_ELLIPSE { point: Vector2 { x: dx, y: dy }, radiusX: r, radiusY: r };
                    t.FillEllipse(&e, brush);
                }
            }
        }
        View::Message(msg) => {
            let r = D2D_RECT_F {
                left: pill_x + 10.0,
                top: pill_y + PILL_PAD,
                right: pill_x + pill_w - 10.0,
                bottom: pill_y + PILL_H - PILL_PAD,
            };
            draw_text_line(
                t,
                fmt,
                brush,
                msg,
                r,
                DWRITE_TEXT_ALIGNMENT_CENTER,
                Rgba::from_colorref(FG, view_alpha),
            );
        }
    }
    unsafe { t.SetTransform(&base_xf) };
}

fn render_and_present(p: &mut Popup) {
    let sc = scale(p);
    let cur_w_dip = p.pill_w.pos.max(BUSY_W);
    update_hooks_rect(p, cur_w_dip);

    // Se a janela precisou ficar maior (ex.: mensagem longa), expande mantendo o centro.
    let needed_w_px = ((cur_w_dip + SHADOW_PAD_X * 2.0) * sc).ceil() as i32;
    if needed_w_px > p.win_w_px {
        p.win_w_px = needed_w_px;
        p.win_x_px = (p.anchor_cx - p.win_w_px as f32 / 2.0).round() as i32;
    }

    let (win_w, win_h) = (p.win_w_px, p.win_h_px);
    let win_w_dip = win_w as f32 / sc;
    let pill_x = (win_w_dip - cur_w_dip) / 2.0;
    let pill_y = SHADOW_PAD_TOP;

    // Transformação de entrada/saída (origin-aware: ancora na borda voltada ao texto selecionado).
    let (master_a, sc_f, dy) = match p.phase {
        Phase::Opening => {
            let e = ease_out(p.open_t);
            let dir = if p.below_anchor { -1.0 } else { 1.0 };
            if p.reduced_motion { (e, 1.0, 0.0) } else { (e, 0.95 + 0.05 * e, dir * 4.0 * (1.0 - e)) }
        }
        Phase::Closing => {
            let e = ease_out(p.close_t);
            let dir = if p.below_anchor { -1.0 } else { 1.0 };
            if p.reduced_motion { (1.0 - e, 1.0, 0.0) } else { (1.0 - e, 1.0 - 0.04 * e, dir * 3.0 * e) }
        }
        Phase::Open => (1.0, 1.0, 0.0),
        Phase::Hidden => (0.0, 0.95, 0.0),
    };

    let origin_y = if p.below_anchor { pill_y } else { pill_y + PILL_H };
    let origin = Vector2 { x: win_w_dip / 2.0, y: origin_y };
    let base_xf = Matrix3x2::scale_around(sc_f, sc_f, origin) * Matrix3x2::translation(0.0, dy);

    let Some(d2d) = p.d2d.as_mut() else { return };
    if !d2d.ensure(win_w, win_h) {
        return;
    }

    let ok = unsafe {
        let t = d2d.target.as_ref().unwrap();
        let brush = d2d.brush.as_ref().unwrap();
        let bind = COM_RECT { left: 0, top: 0, right: win_w, bottom: win_h };
        if t.BindDC(COM_HDC(d2d.memdc as _), &bind).is_err() {
            return;
        }
        t.SetDpi(p.dpi as f32, p.dpi as f32);
        t.BeginDraw();
        t.SetTransform(&Matrix3x2::identity());
        t.Clear(Some(&Rgba(0.0, 0.0, 0.0, 0.0).d2d()));

        t.SetTransform(&base_xf);
        draw_dual_shadow(t, brush, pill_x, pill_y, cur_w_dip, PILL_H, master_a);

        // Fundo da pílula (#1F1F22, raio 8)
        let pill_rr = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F { left: pill_x, top: pill_y, right: pill_x + cur_w_dip, bottom: pill_y + PILL_H },
            radiusX: PILL_R,
            radiusY: PILL_R,
        };
        brush.SetColor(&Rgba::from_colorref(BG, master_a).d2d());
        t.FillRoundedRectangle(&pill_rr, brush);

        // Conteúdo recortado dentro da pílula durante morph de largura
        let clip_rect = D2D_RECT_F {
            left: pill_x + 3.0,
            top: pill_y + 1.0,
            right: pill_x + cur_w_dip - 3.0,
            bottom: pill_y + PILL_H - 1.0,
        };
        t.PushAxisAlignedClip(&clip_rect, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);

        if let Some(prev) = &p.prev_view {
            let out_p = (p.view_t / 0.42).clamp(0.0, 1.0);
            let out_e = ease_out(out_p);
            let out_a = (1.0 - out_e) * master_a;
            let out_s = 1.0 - 0.04 * out_e;
            draw_view(
                t, &d2d.fmt, brush, &d2d.stroke_round,
                prev, &p.labels, &p.prev_buttons,
                pill_x, pill_y, cur_w_dip,
                out_a, out_s, base_xf,
                0.0, 0.0, 0.0, None, 0.0, p.busy_t, p.reduced_motion,
            );
        }

        let (in_a, in_s) = if p.prev_view.is_some() {
            let in_p = ((p.view_t - 0.24) / 0.76).clamp(0.0, 1.0);
            let in_e = ease_out(in_p);
            (in_e * master_a, 0.95 + 0.05 * in_e)
        } else {
            (master_a, 1.0)
        };
        draw_view(
            t, &d2d.fmt, brush, &d2d.stroke_round,
            &p.view, &p.labels, &p.buttons,
            pill_x, pill_y, cur_w_dip,
            in_a, in_s, base_xf,
            p.hover_alpha, p.hover_x.pos, p.hover_w.pos,
            p.pressed, p.press_t, p.busy_t, p.reduced_motion,
        );

        t.PopAxisAlignedClip();

        // Borda interna de 1 px (#3A3A40, inset 0.5 → raio 7.5)
        let border_rr = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: pill_x + 0.5,
                top: pill_y + 0.5,
                right: pill_x + cur_w_dip - 0.5,
                bottom: pill_y + PILL_H - 0.5,
            },
            radiusX: PILL_R - 0.5,
            radiusY: PILL_R - 0.5,
        };
        brush.SetColor(&Rgba::from_colorref(BORDER, master_a).d2d());
        t.DrawRoundedRectangle(&border_rr, brush, 1.0, None);

        t.SetTransform(&Matrix3x2::identity());
        t.EndDraw(None, None).is_ok()
    };

    if !ok {
        d2d.target = None;
        d2d.brush = None;
        return;
    }

    unsafe {
        let screen = GetDC(std::ptr::null_mut());
        let dst = POINT { x: p.win_x_px, y: p.win_y_px };
        let sz = SIZE { cx: win_w, cy: win_h };
        let src = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        UpdateLayeredWindow(p.hwnd, screen, &dst, &sz, d2d.memdc, &src, 0, &blend, ULW_ALPHA);
        ReleaseDC(std::ptr::null_mut(), screen);
    }
}

fn tick(p: &mut Popup) {
    let now = Instant::now();
    let dt = now.duration_since(p.last_frame).as_secs_f32().clamp(0.001, 0.05);
    p.last_frame = now;
    let mut active = false;

    match p.phase {
        Phase::Opening => {
            p.open_t = (p.open_t + dt / OPEN_DUR).min(1.0);
            if p.open_t >= 1.0 {
                p.phase = Phase::Open;
            } else {
                active = true;
            }
        }
        Phase::Closing => {
            p.close_t = (p.close_t + dt / CLOSE_DUR).min(1.0);
            if p.close_t >= 1.0 {
                p.phase = Phase::Hidden;
                stop_frame_timer(p);
                unsafe { ShowWindow(p.hwnd, SW_HIDE) };
                p.view = View::Menu { keyboard: false };
                p.prev_view = None;
                return;
            }
            active = true;
        }
        Phase::Open => {}
        Phase::Hidden => {
            stop_frame_timer(p);
            return;
        }
    }

    // Morph de largura da pílula (preserva velocidade se interrompido).
    if p.pill_w.step(dt, 24.0, 0.92) {
        active = true;
    }

    // Crossfade entre estados (Menu <-> Busy <-> Message).
    if p.prev_view.is_some() {
        p.view_t = (p.view_t + dt / VIEW_DUR).min(1.0);
        if p.view_t >= 1.0 {
            p.prev_view = None;
            p.prev_buttons.clear();
        } else {
            active = true;
        }
    }

    // Destaque deslizante de hover.
    let ha_target = if p.hover.is_some() && matches!(p.view, View::Menu { .. }) { 1.0 } else { 0.0 };
    let kh = 1.0 - (-dt / HOVER_TAU).exp();
    p.hover_alpha += (ha_target - p.hover_alpha) * kh;
    if (ha_target - p.hover_alpha).abs() < 0.008 {
        p.hover_alpha = ha_target;
    } else {
        active = true;
    }
    if p.hover_x.step(dt, 34.0, 0.95) {
        active = true;
    }
    if p.hover_w.step(dt, 34.0, 0.95) {
        active = true;
    }

    // Feedback de pressão scale(0.97).
    let pt_target = if p.pressed.is_some() { 1.0 } else { 0.0 };
    let kp = 1.0 - (-dt / PRESS_TAU).exp();
    p.press_t += (pt_target - p.press_t) * kp;
    if (pt_target - p.press_t).abs() < 0.008 {
        p.press_t = pt_target;
    } else {
        active = true;
    }

    // Animação contínua dos 3 pontos no estado ocupado.
    if matches!(p.view, View::Busy) {
        p.busy_t += dt;
        active = true;
    }

    render_and_present(p);
    if !active {
        stop_frame_timer(p);
    }
}

fn hit_client(p: &Popup, xp: i32, yp: i32) -> Option<usize> {
    if !matches!(p.view, View::Menu { .. }) || p.phase == Phase::Closing || p.phase == Phase::Hidden {
        return None;
    }
    let sc = scale(p);
    let x_dip = xp as f32 / sc;
    let y_dip = yp as f32 / sc;
    let pill_y = SHADOW_PAD_TOP;
    if y_dip < pill_y + PILL_PAD || y_dip >= pill_y + PILL_H - PILL_PAD {
        return None;
    }
    let win_w_dip = p.win_w_px as f32 / sc;
    let cur_w_dip = p.pill_w.pos.max(BUSY_W);
    let menu_w = p.buttons.last().map(|b| b.x + b.w + PILL_PAD).unwrap_or(cur_w_dip);
    let ox = (win_w_dip - cur_w_dip) / 2.0 + (cur_w_dip - menu_w) / 2.0;
    let local_x = x_dip - ox;
    p.buttons.iter().position(|b| local_x >= b.x && local_x < b.x + b.w)
}

fn point_in_pill_screen(p: &Popup, sx: i32, sy: i32) -> bool {
    if p.phase == Phase::Closing || p.phase == Phase::Hidden {
        return false;
    }
    let sc = scale(p);
    let w_px = (p.pill_w.pos.max(BUSY_W) * sc).round();
    let h_px = (PILL_H * sc).round();
    let x0 = (p.anchor_cx - w_px / 2.0).round() as i32;
    let y0 = p.pill_top_px.round() as i32;
    sx >= x0 && sx < x0 + w_px as i32 && sy >= y0 && sy < y0 + h_px as i32
}

fn set_hover(p: &mut Popup, h: Option<usize>) {
    if h == p.hover {
        return;
    }
    if let Some(i) = h {
        if let Some(btn) = p.buttons.get(i) {
            if p.hover_alpha < 0.05 {
                p.hover_x.snap(btn.x);
                p.hover_w.snap(btn.w);
            } else {
                p.hover_x.target = btn.x;
                p.hover_w.target = btn.w;
            }
        }
    }
    p.hover = h;
    start_frame_timer(p);
    render_and_present(p);
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => return MA_NOACTIVATE as LRESULT,
        WM_ERASEBKGND => return 1,
        WM_NCHITTEST => {
            let sx = (l & 0xFFFF) as i16 as i32;
            let sy = ((l >> 16) & 0xFFFF) as i16 as i32;
            let inside = with(|p| point_in_pill_screen(p, sx, sy));
            return if inside { HTCLIENT as LRESULT } else { HTTRANSPARENT as LRESULT };
        }
        WM_SETCURSOR if (l & 0xFFFF) as u32 == HTCLIENT => {
            let is_hand = with(|p| matches!(p.view, View::Menu { .. }) && p.hover.is_some());
            let cursor = if is_hand { IDC_HAND } else { IDC_ARROW };
            SetCursor(LoadCursorW(std::ptr::null_mut(), cursor));
            return 1;
        }
        WM_MOUSEMOVE => {
            let xp = (l & 0xFFFF) as i16 as i32;
            let yp = ((l >> 16) & 0xFFFF) as i16 as i32;
            with(|p| {
                if !matches!(p.view, View::Menu { .. }) {
                    return;
                }
                if !p.tracking {
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    TrackMouseEvent(&mut tme);
                    p.tracking = true;
                    KillTimer(hwnd, T_AUTOHIDE);
                }
                let h = hit_client(p, xp, yp);
                set_hover(p, h);
            });
            return 0;
        }
        WM_MOUSELEAVE => {
            with(|p| {
                p.tracking = false;
                if matches!(p.view, View::Menu { .. }) {
                    set_hover(p, None);
                    if p.phase != Phase::Closing && p.phase != Phase::Hidden {
                        SetTimer(hwnd, T_AUTOHIDE, 2500, None);
                    }
                }
            });
            return 0;
        }
        WM_LBUTTONDOWN => {
            let xp = (l & 0xFFFF) as i16 as i32;
            let yp = ((l >> 16) & 0xFFFF) as i16 as i32;
            with(|p| {
                if let Some(i) = hit_client(p, xp, yp) {
                    p.pressed = Some(i);
                    SetCapture(hwnd);
                    start_frame_timer(p);
                    render_and_present(p);
                }
            });
            return 0;
        }
        WM_LBUTTONUP => {
            let xp = (l & 0xFFFF) as i16 as i32;
            let yp = ((l >> 16) & 0xFFFF) as i16 as i32;
            ReleaseCapture();
            let clicked = with(|p| {
                let pr = p.pressed.take();
                if pr.is_some() {
                    start_frame_timer(p);
                    render_and_present(p);
                }
                if let (Some(pi), Some(hi)) = (pr, hit_client(p, xp, yp)) {
                    (pi == hi).then_some(pi)
                } else {
                    None
                }
            });
            if let Some(i) = clicked {
                PostMessageW(hooks::MAIN_HWND.load(Relaxed) as HWND, WM_CLICKED, i, 0);
            }
            return 0;
        }
        WM_TIMER => {
            match w {
                T_AUTOHIDE | T_MESSAGE => {
                    if !hooks::BUSY.load(Relaxed) {
                        hide();
                    }
                }
                T_FRAME => with(|p| tick(p)),
                _ => {}
            }
            return 0;
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, w, l)
}

/// Ponto de ancoragem para o atalho: o cursor de texto (caret) se o app expõe, senão o mouse.
pub fn caret_or_cursor() -> POINT {
    unsafe {
        let fg = GetForegroundWindow();
        let tid = GetWindowThreadProcessId(fg, std::ptr::null_mut());
        let mut gi: GUITHREADINFO = std::mem::zeroed();
        gi.cbSize = std::mem::size_of::<GUITHREADINFO>() as u32;
        if GetGUIThreadInfo(tid, &mut gi) != 0 && !gi.hwndCaret.is_null() {
            let mut pt = POINT { x: gi.rcCaret.left, y: gi.rcCaret.top };
            ClientToScreen(gi.hwndCaret, &mut pt);
            return pt;
        }
        let mut pt = POINT { x: 0, y: 0 };
        GetCursorPos(&mut pt);
        pt
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn srgb_to_lin(c: f32) -> f32 {
        if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    }

    fn lum(colorref: u32) -> f32 {
        let r = (colorref & 0xff) as f32 / 255.0;
        let g = ((colorref >> 8) & 0xff) as f32 / 255.0;
        let b = ((colorref >> 16) & 0xff) as f32 / 255.0;
        0.2126 * srgb_to_lin(r) + 0.7152 * srgb_to_lin(g) + 0.0722 * srgb_to_lin(b)
    }

    fn contrast(fg: u32, bg: u32) -> f32 {
        let (l1, l2) = (lum(fg), lum(bg));
        (l1.max(l2) + 0.05) / (l1.min(l2) + 0.05)
    }

    #[test]
    fn popup_meets_wcag_aaa() {
        for (name, fg, bg) in [
            ("FG on BG", FG, BG),
            ("FG on HOVER", FG, HOVER),
            ("DIM on BG", DIM, BG),
            ("DIM on HOVER", DIM, HOVER),
            ("ACCENT on BG", ACCENT, BG),
        ] {
            let ratio = contrast(fg, bg);
            assert!(ratio >= 7.0, "popup {name} contrast {ratio:.2}:1 < 7.0:1 (AAA)");
        }
    }

    #[test]
    fn easing_and_spring_work() {
        assert_eq!(ease_out(0.0), 0.0);
        assert_eq!(ease_out(1.0), 1.0);
        // ease-out forte: avança bem mais que 0.5 em t = 0.25
        assert!(ease_out(0.25) > 0.65);

        let mut s = Spring::settled(435.0);
        s.target = 38.0;
        for _ in 0..4 {
            assert!(s.step(0.016, 24.0, 0.92));
        }
        // Interrupção preserva velocidade e converge para novo alvo
        let mid_vel = s.vel;
        assert!(mid_vel < 0.0);
        s.target = 231.0;
        for _ in 0..60 {
            s.step(0.016, 24.0, 0.92);
        }
        assert!((s.pos - 231.0).abs() < 0.1);
    }
}
