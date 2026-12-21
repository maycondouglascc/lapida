//! A caixinha: janela que nunca rouba o foco, desenhada com GDI.

use std::cell::RefCell;
use std::sync::atomic::Ordering::Relaxed;

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Dwm::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::UI::HiDpi::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::hooks;

pub const WM_CLICKED: u32 = WM_APP + 20; // wparam = modo
const WM_MOUSELEAVE: u32 = 0x02A3;
const T_AUTOHIDE: usize = 1;
const T_ANIM: usize = 2;
const T_MESSAGE: usize = 3;

const BG: u32 = rgb(0x1f, 0x1f, 0x22);
const HOVER: u32 = rgb(0x3a, 0x3a, 0x40);
const FG: u32 = rgb(0xf2, 0xf2, 0xf4);
const DIM: u32 = rgb(0x8e, 0x8e, 0x96);
const ACCENT: u32 = rgb(0xc4, 0xb5, 0xff);

const fn rgb(r: u8, g: u8, b: u8) -> u32 {
    r as u32 | (g as u32) << 8 | (b as u32) << 16
}

#[derive(PartialEq)]
enum View {
    Menu,
    Busy(u32),
    Message(String),
}

struct Popup {
    hwnd: HWND,
    labels: Vec<String>,
    buttons: Vec<RECT>,
    hover: Option<usize>,
    view: View,
    dpi: u32,
    font: HFONT,
    font_dpi: u32,
    tracking: bool,
}

thread_local! {
    static P: RefCell<Option<Popup>> = const { RefCell::new(None) };
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn scale(v: i32, dpi: u32) -> i32 {
    v * dpi as i32 / 96
}

pub fn create(labels: Vec<String>) {
    unsafe {
        let hinst = windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(std::ptr::null());
        let class = wide("LapidaPopup");
        let wc = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(wndproc),
            hInstance: hinst,
            hCursor: LoadCursorW(std::ptr::null_mut(), IDC_HAND),
            lpszClassName: class.as_ptr(),
            ..std::mem::zeroed()
        };
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            class.as_ptr(),
            wide("Lapida").as_ptr(),
            WS_POPUP,
            0, 0, 10, 10,
            std::ptr::null_mut(), std::ptr::null_mut(), hinst, std::ptr::null(),
        );
        let round: u32 = 2; // DWMWCP_ROUND
        DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE as u32, &round as *const _ as _, 4);
        let border: u32 = rgb(0x3a, 0x3a, 0x40);
        DwmSetWindowAttribute(hwnd, DWMWA_BORDER_COLOR as u32, &border as *const _ as _, 4);
        hooks::MODE_COUNT.store(labels.len() as i32, Relaxed);
        hooks::POPUP_HWND.store(hwnd as isize, Relaxed);
        P.set(Some(Popup {
            hwnd,
            labels,
            buttons: vec![],
            hover: None,
            view: View::Menu,
            dpi: 96,
            font: std::ptr::null_mut(),
            font_dpi: 0,
            tracking: false,
        }));
    }
}

/// Troca os rótulos dos modos (a tela de configuração salvou modos novos).
pub fn set_labels(labels: Vec<String>) {
    hooks::MODE_COUNT.store(labels.len() as i32, Relaxed);
    with(|p| {
        p.labels = labels;
        p.hover = None;
    });
}

fn with<R>(f: impl FnOnce(&mut Popup) -> R) -> R {
    P.with_borrow_mut(|p| f(p.as_mut().expect("popup::create")))
}

unsafe fn ensure_font(p: &mut Popup) {
    if p.font_dpi != p.dpi {
        if !p.font.is_null() {
            DeleteObject(p.font);
        }
        p.font = CreateFontW(
            -scale(13, p.dpi), 0, 0, 0, 600, 0, 0, 0, 1, 0, 0, 5 /* CLEARTYPE */, 0,
            wide("Segoe UI").as_ptr(),
        );
        p.font_dpi = p.dpi;
    }
}

fn label(p: &Popup, i: usize) -> String {
    if hooks::KEYBOARD_MODE.load(Relaxed) {
        format!("{}  {}", i + 1, p.labels[i])
    } else {
        p.labels[i].clone()
    }
}

/// Calcula tamanho e botões; devolve (largura, altura).
unsafe fn layout(p: &mut Popup) -> (i32, i32) {
    ensure_font(p);
    let dc = GetDC(p.hwnd);
    let old = SelectObject(dc, p.font);
    let pad = scale(4, p.dpi);
    let bpad = scale(11, p.dpi);
    let h = scale(34, p.dpi);
    let mut x = pad;
    p.buttons.clear();
    for i in 0..p.labels.len() {
        let t: Vec<u16> = label(p, i).encode_utf16().collect();
        let mut sz = SIZE { cx: 0, cy: 0 };
        GetTextExtentPoint32W(dc, t.as_ptr(), t.len() as i32, &mut sz);
        let w = sz.cx + bpad * 2;
        p.buttons.push(RECT { left: x, top: pad, right: x + w, bottom: h - pad });
        x += w + scale(2, p.dpi);
    }
    SelectObject(dc, old);
    ReleaseDC(p.hwnd, dc);
    (x - scale(2, p.dpi) + pad, h)
}

fn work_area(pt: POINT) -> (RECT, u32) {
    unsafe {
        let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        GetMonitorInfoW(mon, &mut mi);
        let (mut dx, mut dy) = (96u32, 96u32);
        GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
        (mi.rcWork, dx)
    }
}

pub fn is_visible() -> bool {
    hooks::VISIBLE.load(Relaxed)
}

pub fn show(anchor: POINT, keyboard: bool) {
    hooks::KEYBOARD_MODE.store(keyboard, Relaxed);
    with(|p| unsafe {
        let (work, dpi) = work_area(anchor);
        p.dpi = dpi;
        p.view = View::Menu;
        p.hover = None;
        let (w, h) = layout(p);
        let gap = scale(14, dpi);
        let mut x = anchor.x - w / 2;
        let mut y = anchor.y - h - gap;
        if y < work.top {
            y = anchor.y + scale(24, dpi);
        }
        x = x.clamp(work.left + 4, (work.right - w - 4).max(work.left));
        y = y.clamp(work.top, (work.bottom - h).max(work.top));
        for (a, v) in hooks::RECT.iter().zip([x, y, x + w, y + h]) {
            a.store(v, Relaxed);
        }
        SetWindowPos(p.hwnd, HWND_TOPMOST, x, y, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        InvalidateRect(p.hwnd, std::ptr::null(), 0);
        hooks::VISIBLE.store(true, Relaxed);
        SetTimer(p.hwnd, T_AUTOHIDE, if keyboard { 8000 } else { 4000 }, None);
    });
}

pub fn hide() {
    with(|p| unsafe {
        hooks::VISIBLE.store(false, Relaxed);
        hooks::KEYBOARD_MODE.store(false, Relaxed);
        for t in [T_AUTOHIDE, T_ANIM, T_MESSAGE] {
            KillTimer(p.hwnd, t);
        }
        ShowWindow(p.hwnd, SW_HIDE);
        p.view = View::Menu;
    });
}

pub fn set_busy() {
    with(|p| unsafe {
        hooks::KEYBOARD_MODE.store(false, Relaxed);
        KillTimer(p.hwnd, T_AUTOHIDE);
        p.view = View::Busy(0);
        p.hover = None;
        SetTimer(p.hwnd, T_ANIM, 300, None);
        InvalidateRect(p.hwnd, std::ptr::null(), 0);
    });
}

pub fn message(text: &str, ms: u32) {
    if !is_visible() {
        return;
    }
    with(|p| unsafe {
        KillTimer(p.hwnd, T_ANIM);
        KillTimer(p.hwnd, T_AUTOHIDE);
        p.view = View::Message(text.to_string());
        SetTimer(p.hwnd, T_MESSAGE, ms, None);
        InvalidateRect(p.hwnd, std::ptr::null(), 0);
    });
}

unsafe fn paint(p: &mut Popup) {
    let mut ps: PAINTSTRUCT = std::mem::zeroed();
    let hdc = BeginPaint(p.hwnd, &mut ps);
    let mut rc: RECT = std::mem::zeroed();
    GetClientRect(p.hwnd, &mut rc);
    let mem = CreateCompatibleDC(hdc);
    let bmp = CreateCompatibleBitmap(hdc, rc.right, rc.bottom);
    let old_bmp = SelectObject(mem, bmp);
    let bg = CreateSolidBrush(BG);
    FillRect(mem, &rc, bg);
    DeleteObject(bg);
    ensure_font(p);
    let old_font = SelectObject(mem, p.font);
    SetBkMode(mem, TRANSPARENT as i32);
    let center = DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX;
    match &p.view {
        View::Menu => {
            for i in 0..p.buttons.len() {
                let mut r = p.buttons[i];
                if p.hover == Some(i) {
                    let br = CreateSolidBrush(HOVER);
                    let old_b = SelectObject(mem, br);
                    let old_p = SelectObject(mem, GetStockObject(NULL_PEN));
                    let rad = scale(8, p.dpi);
                    RoundRect(mem, r.left, r.top, r.right + 1, r.bottom + 1, rad, rad);
                    SelectObject(mem, old_p);
                    SelectObject(mem, old_b);
                    DeleteObject(br);
                }
                let text = label(p, i);
                if hooks::KEYBOARD_MODE.load(Relaxed) {
                    // número em cinza, rótulo em branco
                    let (num, rest) = text.split_at(1);
                    let mut nw: Vec<u16> = num.encode_utf16().collect();
                    let rw: Vec<u16> = rest.encode_utf16().collect();
                    let mut total = SIZE { cx: 0, cy: 0 };
                    let all: Vec<u16> = text.encode_utf16().collect();
                    GetTextExtentPoint32W(mem, all.as_ptr(), all.len() as i32, &mut total);
                    let mut nsz = SIZE { cx: 0, cy: 0 };
                    GetTextExtentPoint32W(mem, nw.as_ptr(), nw.len() as i32, &mut nsz);
                    let x0 = r.left + (r.right - r.left - total.cx) / 2;
                    r.left = x0;
                    SetTextColor(mem, DIM);
                    DrawTextW(mem, nw.as_mut_ptr(), nw.len() as i32, &mut r, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
                    r.left = x0 + nsz.cx;
                    SetTextColor(mem, FG);
                    let mut rw = rw;
                    DrawTextW(mem, rw.as_mut_ptr(), rw.len() as i32, &mut r, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
                } else {
                    SetTextColor(mem, FG);
                    let mut t: Vec<u16> = text.encode_utf16().collect();
                    DrawTextW(mem, t.as_mut_ptr(), t.len() as i32, &mut r, center);
                }
            }
        }
        View::Busy(n) => {
            let dots = ["   ", ".  ", ".. ", "..."][(*n % 4) as usize];
            let mut r = rc;
            r.right = rc.right * 62 / 100;
            SetTextColor(mem, ACCENT);
            let mut t: Vec<u16> = format!("{}{dots}", if hooks::LOADING.load(Relaxed) { "Carregando modelo" } else { "Formatando" }).encode_utf16().collect();
            DrawTextW(mem, t.as_mut_ptr(), t.len() as i32, &mut r, center);
            let mut r2 = rc;
            r2.left = r.right;
            SetTextColor(mem, DIM);
            let mut t2: Vec<u16> = "Esc cancela".encode_utf16().collect();
            DrawTextW(mem, t2.as_mut_ptr(), t2.len() as i32, &mut r2, center);
        }
        View::Message(m) => {
            let mut r = rc;
            SetTextColor(mem, FG);
            let mut t: Vec<u16> = m.encode_utf16().collect();
            DrawTextW(mem, t.as_mut_ptr(), t.len() as i32, &mut r, center | DT_END_ELLIPSIS);
        }
    }
    BitBlt(hdc, 0, 0, rc.right, rc.bottom, mem, 0, 0, SRCCOPY);
    SelectObject(mem, old_font);
    SelectObject(mem, old_bmp);
    DeleteObject(bmp);
    DeleteDC(mem);
    EndPaint(p.hwnd, &ps);
}

fn hit(p: &Popup, l: LPARAM) -> Option<usize> {
    let x = (l & 0xFFFF) as i16 as i32;
    let y = ((l >> 16) & 0xFFFF) as i16 as i32;
    p.buttons
        .iter()
        .position(|r| x >= r.left && x < r.right && y >= r.top && y < r.bottom)
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => return MA_NOACTIVATE as LRESULT,
        WM_ERASEBKGND => return 1,
        WM_PAINT => {
            with(|p| paint(p));
            return 0;
        }
        WM_MOUSEMOVE => {
            with(|p| {
                if p.view != View::Menu {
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
                let h = hit(p, l);
                if h != p.hover {
                    p.hover = h;
                    InvalidateRect(hwnd, std::ptr::null(), 0);
                }
            });
            return 0;
        }
        WM_MOUSELEAVE => {
            with(|p| {
                p.tracking = false;
                if p.view == View::Menu {
                    p.hover = None;
                    InvalidateRect(hwnd, std::ptr::null(), 0);
                    SetTimer(hwnd, T_AUTOHIDE, 2500, None);
                }
            });
            return 0;
        }
        WM_LBUTTONUP => {
            let clicked = with(|p| if p.view == View::Menu { hit(p, l) } else { None });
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
                T_ANIM => with(|p| {
                    if let View::Busy(n) = &mut p.view {
                        *n += 1;
                        InvalidateRect(hwnd, std::ptr::null(), 0);
                    }
                }),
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

#[allow(dead_code)]
fn _unused() {
    let _ = VK_ESCAPE;
}
