//! Janela de configurações nativa: Win32 + Direct2D, no mesmo processo e na mesma thread
//! da interface do app. Sem navegador e sem servidor. Abre em poucos milissegundos e, ao
//! fechar, libera tudo o que criou.
//!
//! Estrutura: a janela principal desenha a barra lateral e o rodapé (Salvar/Descartar);
//! uma janela filha desenha a página com rolagem e hospeda os campos de texto (EDIT nativos).

mod data;
mod gfx;
mod view;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::Registry::*;
use windows_sys::Win32::UI::HiDpi::AdjustWindowRectExForDpi;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use data::{Draft, ModelFile};
use gfx::{Color, Rect, Surface};

// ---------- constantes ----------

pub(crate) const SIDER: f32 = 224.0;
pub(crate) const FOOTER: f32 = 64.0;
const WIN_W: f32 = 960.0;
const WIN_H: f32 = 700.0;

const WM_STATUS: u32 = WM_APP + 40;
const WM_TRY_DONE: u32 = WM_APP + 41;
const WM_MOUSELEAVE: u32 = 0x02A3;
const T_ANIM: usize = 1;
const T_STATUS: usize = 2;
const T_MSG: usize = 3;

// Estilos e mensagens de EDIT (definidos aqui para não depender dos tipos do crate).
const ES_MULTILINE: u32 = 0x0004;
const ES_AUTOVSCROLL: u32 = 0x0040;
const ES_AUTOHSCROLL: u32 = 0x0080;
const ES_WANTRETURN: u32 = 0x1000;
const ES_READONLY: u32 = 0x0800;
const ES_NUMBER: u32 = 0x2000;
const EM_SETSEL: u32 = 0x00B1;
const EM_LIMITTEXT: u32 = 0x00C5;
const EM_SETMARGINS: u32 = 0x00D3;
const EN_SETFOCUS: u32 = 0x0100;
const EN_KILLFOCUS: u32 = 0x0200;
const EN_CHANGE: u32 = 0x0300;

/// Campos de texto nativos (índices em `Ui::edits`).
pub(crate) mod field {
    pub const NAME: usize = 0;
    pub const INSTR: usize = 1;
    pub const BASE: usize = 2;
    pub const TRY: usize = 3;
    pub const OUT: usize = 4;
    pub const CTX: usize = 5;
    pub const THREADS: usize = 6;
    pub const PORT: usize = 7;
    pub const EXTRA: usize = 8;
    pub const SERVER: usize = 9;
    pub const COUNT: usize = 10;
    pub fn multiline(i: usize) -> bool {
        matches!(i, INSTR | BASE | TRY | OUT)
    }
}

// ---------- tipos ----------

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum Page {
    General,
    Modes,
    Model,
    Advanced,
}

pub(crate) const PAGES: [Page; 4] = [Page::General, Page::Modes, Page::Model, Page::Advanced];

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum Tg {
    AutoPopup,
    Autostart,
    Mtp,
    Preload,
    Log,
}

/// Identifica cada peça clicável (e a chave das animações).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum Id {
    None,
    Nav(u8),
    Toggle(Tg),
    Device(u8),
    Model(u16),
    Slider,
    Hotkey,
    ModeItem(u8),
    BaseItem,
    AddMode,
    Restore,
    Up,
    Down,
    Remove,
    Try,
    Save,
    Discard,
    Engine,
    OpenLog,
    OpenFolder,
    Field(u8),
    Scroll,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Sel {
    Mode(usize),
    Base,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum EngState {
    Ready,
    Loading,
    Sleeping,
    Missing,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Status {
    pub engine: EngState,
    pub engine_mb: u64,
    pub app_mb: u64,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Tone {
    Info,
    Success,
    Warning,
    Error,
}

/// Cores no padrão do Ant Design v5 (claro e escuro).
#[derive(Clone, Copy)]
pub(crate) struct Theme {
    pub primary: Color,
    pub primary_hover: Color,
    pub primary_active: Color,
    pub primary_text: Color,
    pub primary_text_hover: Color,
    pub primary_text_active: Color,
    pub primary_bg: Color,
    pub primary_border: Color,
    pub success: Color,
    pub warning: Color,
    pub error: Color,
    pub error_bg: Color,
    pub text: Color,
    pub text2: Color,
    pub text3: Color,
    pub text_dis: Color,
    pub border: Color,
    pub border2: Color,
    pub fill: Color,
    pub fill2: Color,
    pub fill3: Color,
    pub layout: Color,
    pub bg: Color,
    pub switch_off: Color,
}

impl Theme {
    fn light() -> Theme {
        Theme {
            primary: Color::hex(0x0f55b0),
            primary_hover: Color::hex(0x0a428f),
            primary_active: Color::hex(0x07316e),
            primary_text: Color::hex(0x094494),
            primary_text_hover: Color::hex(0x063578),
            primary_text_active: Color::hex(0x04285c),
            primary_bg: Color::hex(0xe6f4ff),
            primary_border: Color::hex(0x91caff),
            success: Color::hex(0x1b6308),
            warning: Color::hex(0x7c4a00),
            error: Color::hex(0xa60c1c),
            error_bg: Color::hex(0xfff2f0),
            text: Color::hex(0x141414),
            text2: Color::hex(0x333333),
            text3: Color::hex(0x474747),
            text_dis: Color::hex(0x4d4d4d),
            border: Color::hex(0xd9d9d9),
            border2: Color::hex(0xf0f0f0),
            fill: Color::rgba(0, 0, 0, 0.06),
            fill2: Color::rgba(0, 0, 0, 0.04),
            fill3: Color::rgba(0, 0, 0, 0.02),
            layout: Color::hex(0xf5f5f5),
            bg: Color::hex(0xffffff),
            switch_off: Color::rgba(0, 0, 0, 0.25),
        }
    }

    fn dark() -> Theme {
        Theme {
            primary: Color::hex(0x0a4ba0),
            primary_hover: Color::hex(0x0f55b0),
            primary_active: Color::hex(0x07397d),
            primary_text: Color::hex(0x82c8ff),
            primary_text_hover: Color::hex(0xa6d8ff),
            primary_text_active: Color::hex(0x70beff),
            primary_bg: Color::hex(0x111a2c),
            primary_border: Color::hex(0x28568f),
            success: Color::hex(0x73d13d),
            warning: Color::hex(0xffc53d),
            error: Color::hex(0xff8f91),
            error_bg: Color::hex(0x2c1618),
            text: Color::hex(0xf7f7f7),
            text2: Color::hex(0xdedede),
            text3: Color::hex(0xc9c9c9),
            text_dis: Color::hex(0xc0c0c0),
            border: Color::hex(0x424242),
            border2: Color::hex(0x303030),
            fill: Color::rgba(255, 255, 255, 0.12),
            fill2: Color::rgba(255, 255, 255, 0.08),
            fill3: Color::rgba(255, 255, 255, 0.04),
            layout: Color::hex(0x000000),
            bg: Color::hex(0x141414),
            switch_off: Color::rgba(255, 255, 255, 0.25),
        }
    }
}

/// Estado de uma das duas janelas (ponteiro, animação, áreas clicáveis).
#[derive(Default)]
pub(crate) struct Pane {
    pub hits: Vec<(Id, Rect)>,
    pub hover: Id,
    pub last_paint: Option<Instant>,
    pub animating: bool,
    pub tracking: bool,
    surface: Surface,
}

impl Default for Id {
    fn default() -> Self {
        Id::None
    }
}

pub(crate) struct Ui {
    pub main: HWND,
    pub body: HWND,
    pub dpi: u32,
    pub dark: bool,
    pub th: Theme,
    pub page: Page,
    pub saved: Draft,
    pub draft: Draft,
    pub models: Vec<ModelFile>,
    pub status: Option<Status>,
    pub status_pending: bool,
    pub engine_busy: bool,
    pub sel: Sel,
    pub pressed: Id,
    pub main_pane: Pane,
    pub body_pane: Pane,
    pub body_dirty: bool,
    pub anims: HashMap<(Id, u8), f32>,
    pub anim_flag: bool,
    pub dt: f32,
    pub scroll: f32,
    pub content_h: f32,
    pub recording: bool,
    pub dragging: bool,
    pub msg: Option<(String, Tone, Instant)>,
    pub try_text: String,
    pub try_out: Option<Result<(String, u128), String>>,
    pub trying: bool,
    pub edits: [HWND; field::COUNT],
    pub edit_rects: [Option<RECT>; field::COUNT],
    pub placed: Vec<(usize, Rect)>,
    pub focus_edit: Option<usize>,
    edit_font: HFONT,
}

thread_local! {
    static UI: RefCell<Option<Ui>> = const { RefCell::new(None) };
    /// Durante SetWindowTextW feito pelo próprio código: ignora o EN_CHANGE.
    static SYNCING: Cell<bool> = const { Cell::new(false) };
    /// Cores dos EDIT (texto, fundo, pincel), lidas sem tocar no estado principal.
    static EDIT_COLORS: Cell<(u32, u32, HBRUSH, u32, HBRUSH)> = const { Cell::new((0, 0, std::ptr::null_mut(), 0, std::ptr::null_mut())) };
}

/// Mexe no estado, se ele estiver disponível (nunca reentra: falha em silêncio).
fn with_ui<R>(f: impl FnOnce(&mut Ui) -> R) -> Option<R> {
    UI.with(|cell| {
        let mut g = cell.try_borrow_mut().ok()?;
        g.as_mut().map(f)
    })
}

impl Ui {
    /// Valor animado: aproxima-se do alvo com suavização exponencial (~60 ms).
    pub fn anim(&mut self, key: (Id, u8), target: f32) -> f32 {
        let k = 1.0 - (-self.dt / 0.06).exp();
        let v = self.anims.entry(key).or_insert(target);
        *v += (target - *v) * k;
        if (target - *v).abs() < 0.003 {
            *v = target;
        } else {
            self.anim_flag = true;
        }
        *v
    }

    pub fn dirty(&self) -> bool {
        self.draft != self.saved
    }

    pub fn px(&self, v: f32) -> i32 {
        (v * self.dpi as f32 / 96.0).round() as i32
    }

    pub fn dip(&self, v: i32) -> f32 {
        v as f32 * 96.0 / self.dpi as f32
    }

    pub fn say(&mut self, text: impl Into<String>, tone: Tone) {
        self.msg = Some((text.into(), tone, Instant::now()));
        unsafe {
            InvalidateRect(self.main, std::ptr::null(), 0);
            if tone == Tone::Success || tone == Tone::Info {
                SetTimer(self.main, T_MSG, 4000, None);
            }
        }
    }
}

// ---------- abrir / fechar ----------

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn system_dark() -> bool {
    // LAPIDA_THEME=light|dark força um tema (útil para conferir o visual).
    match std::env::var("LAPIDA_THEME").as_deref() {
        Ok("light") => return false,
        Ok("dark") => return true,
        _ => {}
    }
    unsafe {
        let mut v: u32 = 1;
        let mut size = 4u32;
        let ok = RegGetValueW(
            HKEY_CURRENT_USER,
            wide(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize").as_ptr(),
            wide("AppsUseLightTheme").as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            &mut v as *mut u32 as *mut _,
            &mut size,
        ) == 0;
        ok && v == 0
    }
}

/// A janela de configurações (ou um dos seus campos) é esta?
pub fn owns(hwnd: HWND) -> bool {
    if hwnd.is_null() {
        return false;
    }
    let root = unsafe { GetAncestor(hwnd, GA_ROOT) };
    with_ui(|ui| ui.main == root).unwrap_or(false)
}

/// Abre a janela (ou traz para frente, se já estiver aberta).
pub fn open() {
    if let Some(main) = with_ui(|ui| ui.main) {
        unsafe {
            if IsIconic(main) != 0 {
                ShowWindow(main, SW_RESTORE);
            }
            SetForegroundWindow(main);
        }
        return;
    }
    unsafe { create() };
}

unsafe fn register_classes(hinst: HINSTANCE) {
    static DONE: std::sync::Once = std::sync::Once::new();
    DONE.call_once(|| {
        let cursor = LoadCursorW(std::ptr::null_mut(), IDC_ARROW);
        let main = wide("LapidaSettings");
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(main_proc),
            hInstance: hinst,
            hCursor: cursor,
            hIcon: crate::app_icon(),
            lpszClassName: main.as_ptr(),
            ..std::mem::zeroed()
        });
        let body = wide("LapidaSettingsBody");
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(body_proc),
            hInstance: hinst,
            hCursor: cursor,
            lpszClassName: body.as_ptr(),
            ..std::mem::zeroed()
        });
    });
}

unsafe fn create() {
    let t0 = Instant::now();
    let hinst = windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(std::ptr::null());
    register_classes(hinst);

    // Tamanho: 960×700 DIPs, limitado à área de trabalho do monitor do cursor.
    let mut pt = POINT { x: 0, y: 0 };
    GetCursorPos(&mut pt);
    let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
    let mut mi: MONITORINFO = std::mem::zeroed();
    mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
    GetMonitorInfoW(mon, &mut mi);
    let mut dpi_x = 96u32;
    let mut dpi_y = 96u32;
    windows_sys::Win32::UI::HiDpi::GetDpiForMonitor(mon, windows_sys::Win32::UI::HiDpi::MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y);
    let dpi = dpi_x.max(96);
    let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN;
    let work = mi.rcWork;
    let scale = |v: f32| (v * dpi as f32 / 96.0).round() as i32;
    let mut rc = RECT { left: 0, top: 0, right: scale(WIN_W), bottom: scale(WIN_H) };
    AdjustWindowRectExForDpi(&mut rc, style, 0, 0, dpi);
    let (mut w, mut h) = (rc.right - rc.left, rc.bottom - rc.top);
    let (ww, wh) = (work.right - work.left, work.bottom - work.top);
    w = w.min(ww - 16);
    h = h.min(wh - 16);
    let x = work.left + (ww - w) / 2;
    let y = work.top + (wh - h) / 2;

    let dark = system_dark();
    let draft = data::load();
    let models = data::models(&crate::config::current().dir);
    let ui = Ui {
        main: std::ptr::null_mut(),
        body: std::ptr::null_mut(),
        dpi,
        dark,
        th: if dark { Theme::dark() } else { Theme::light() },
        page: Page::General,
        saved: draft.clone(),
        draft,
        models,
        status: None,
        status_pending: false,
        engine_busy: false,
        sel: Sel::Mode(0),
        pressed: Id::None,
        main_pane: Pane::default(),
        body_pane: Pane::default(),
        body_dirty: true,
        anims: HashMap::new(),
        anim_flag: false,
        dt: 0.016,
        scroll: 0.0,
        content_h: 0.0,
        recording: false,
        dragging: false,
        msg: None,
        try_text: SAMPLE.to_string(),
        try_out: None,
        trying: false,
        edits: [std::ptr::null_mut(); field::COUNT],
        edit_rects: [None; field::COUNT],
        placed: vec![],
        focus_edit: None,
        edit_font: std::ptr::null_mut(),
    };
    UI.with_borrow_mut(|u| *u = Some(ui));
    set_edit_colors();

    let main = CreateWindowExW(
        0,
        wide("LapidaSettings").as_ptr(),
        wide("Lapida · Configurações").as_ptr(),
        style,
        x, y, w, h,
        std::ptr::null_mut(), std::ptr::null_mut(), hinst, std::ptr::null(),
    );
    let on: i32 = dark as i32;
    DwmSetWindowAttribute(main, 20 /* DWMWA_USE_IMMERSIVE_DARK_MODE */, &on as *const _ as _, 4);
    let body = CreateWindowExW(
        0,
        wide("LapidaSettingsBody").as_ptr(),
        std::ptr::null(),
        WS_CHILD | WS_VISIBLE | WS_CLIPCHILDREN,
        0, 0, 10, 10,
        main, std::ptr::null_mut(), hinst, std::ptr::null(),
    );
    let mut edits = [std::ptr::null_mut(); field::COUNT];
    for (i, e) in edits.iter_mut().enumerate() {
        let mut style = WS_CHILD | WS_TABSTOP;
        style |= if field::multiline(i) { ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN } else { ES_AUTOHSCROLL };
        if i == field::OUT {
            style |= ES_READONLY;
        }
        if matches!(i, field::CTX | field::THREADS | field::PORT) {
            style |= ES_NUMBER;
        }
        *e = CreateWindowExW(0, wide("EDIT").as_ptr(), std::ptr::null(), style, 0, 0, 0, 0, body, (100 + i) as _, hinst, std::ptr::null());
        SendMessageW(*e, EM_LIMITTEXT, if i == field::NAME { 24 } else { 20_000 }, 0);
        SendMessageW(*e, EM_SETMARGINS, 3 /* EC_LEFTMARGIN|EC_RIGHTMARGIN */, 0);
    }
    with_ui(|ui| {
        ui.main = main;
        ui.body = body;
        ui.edits = edits;
    });
    apply_fonts();
    layout_children();
    sync_edits();
    ShowWindow(main, SW_SHOW);
    SetForegroundWindow(main);
    SetTimer(main, T_STATUS, 2000, None);
    request_status();
    crate::log(&format!("configurações abertas em {} ms", t0.elapsed().as_millis()));
}

const SAMPLE: &str = "então tipo eu queria ver com você se dá pra gente marcar aquela reunião né pra semana que vem \
porque assim eu preciso fechar o orçamento até sexta e aí eu preciso da sua aprovação antes";

/// Fonte dos EDIT no DPI atual (Segoe UI 14 px, como o resto da tela).
fn apply_fonts() {
    let Some((edits, dpi, old)) = with_ui(|ui| (ui.edits, ui.dpi, ui.edit_font)) else { return };
    unsafe {
        let font = CreateFontW(
            -((14 * dpi as i32) / 96), 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5 /* CLEARTYPE */, 0,
            wide("Segoe UI").as_ptr(),
        );
        for e in edits {
            SendMessageW(e, WM_SETFONT, font as usize, 0);
        }
        if !old.is_null() {
            DeleteObject(old);
        }
        with_ui(|ui| ui.edit_font = font);
    }
}

fn set_edit_colors() {
    let Some(th) = with_ui(|ui| ui.th) else { return };
    let (old_a, old_b) = {
        let c = EDIT_COLORS.get();
        (c.2, c.4)
    };
    unsafe {
        let text = th.text.colorref(th.bg);
        let bg = th.bg.colorref(th.bg);
        let out_bg = th.fill3.colorref(th.bg);
        let brush = CreateSolidBrush(bg);
        let out_brush = CreateSolidBrush(out_bg);
        EDIT_COLORS.set((text, bg, brush, out_bg, out_brush));
        if !old_a.is_null() {
            DeleteObject(old_a);
            DeleteObject(old_b);
        }
    }
}

/// Posiciona a janela filha (página) entre a barra lateral e o rodapé.
fn layout_children() {
    let Some((main, body, sider, footer)) = with_ui(|ui| (ui.main, ui.body, ui.px(SIDER), ui.px(FOOTER))) else { return };
    unsafe {
        let mut rc = std::mem::zeroed();
        GetClientRect(main, &mut rc);
        SetWindowPos(body, std::ptr::null_mut(), sider, 0, rc.right - sider, rc.bottom - footer, SWP_NOZORDER | SWP_NOACTIVATE);
    }
}

/// Copia o rascunho para os campos de texto (sem disparar EN_CHANGE).
fn sync_edits() {
    let Some(pairs) = with_ui(|ui| {
        let d = &ui.draft;
        let (name, instr) = match ui.sel {
            Sel::Mode(i) if i < d.modes.len() => (d.modes[i].label.clone(), d.modes[i].instruction.clone()),
            _ => (String::new(), String::new()),
        };
        let out = match &ui.try_out {
            Some(Ok((t, _))) => t.clone(),
            _ => String::new(),
        };
        let texts = [
            name, instr, d.base.clone(), ui.try_text.clone(), out,
            d.ctx.clone(), d.threads.clone(), d.port.clone(), d.extra_args.clone(), d.server.clone(),
        ];
        ui.edits.iter().copied().zip(texts).collect::<Vec<_>>()
    }) else { return };
    SYNCING.set(true);
    for (h, t) in pairs {
        let cur = get_text(h);
        if cur != t {
            // EDIT multilinha quer CRLF
            let t = t.replace("\r\n", "\n").replace('\n', "\r\n");
            unsafe { SetWindowTextW(h, wide(&t).as_ptr()) };
        }
    }
    SYNCING.set(false);
}

fn get_text(h: HWND) -> String {
    unsafe {
        let n = GetWindowTextLengthW(h);
        let mut buf = vec![0u16; n as usize + 1];
        let got = GetWindowTextW(h, buf.as_mut_ptr(), buf.len() as i32);
        String::from_utf16_lossy(&buf[..got.max(0) as usize]).replace("\r\n", "\n")
    }
}

fn invalidate_body() {
    with_ui(|ui| {
        ui.body_dirty = true;
        unsafe { InvalidateRect(ui.body, std::ptr::null(), 0) };
    });
}

fn invalidate_all() {
    with_ui(|ui| unsafe {
        ui.body_dirty = true;
        InvalidateRect(ui.main, std::ptr::null(), 0);
        InvalidateRect(ui.body, std::ptr::null(), 0);
    });
}

// ---------- status do motor (em segundo plano) ----------

fn request_status() {
    let Some(main) = with_ui(|ui| {
        if ui.status_pending {
            return None;
        }
        ui.status_pending = true;
        Some(ui.main)
    })
    .flatten() else { return };
    let main = main as usize;
    std::thread::spawn(move || {
        let eng = crate::engine::get();
        let engine = if !eng.server_exists() {
            EngState::Missing
        } else if eng.is_running() {
            if eng.ready_now() { EngState::Ready } else { EngState::Loading }
        } else {
            EngState::Sleeping
        };
        let app_mb = crate::engine::process_memory_mb(unsafe { windows_sys::Win32::System::Threading::GetCurrentProcess() });
        let st = Box::new(Status { engine, engine_mb: eng.memory_mb(), app_mb });
        let p = Box::into_raw(st);
        if unsafe { PostMessageW(main as HWND, WM_STATUS, 0, p as LPARAM) } == 0 {
            drop(unsafe { Box::from_raw(p) });
        }
    });
}

// ---------- ações ----------

/// Efeitos que precisam rodar fora do empréstimo do estado (mandam mensagens às janelas).
#[derive(Debug)]
enum Fx {
    Sync,
    /// Foco num campo; seleciona tudo se for de uma linha (como no Tab do Windows).
    Focus(usize),
    /// Foco num campo sem mexer na seleção (clique na moldura).
    FocusKeep(usize),
    FocusBody,
    Save,
    Try,
    Engine(bool),
    Open(&'static str),
    PauseHotkey(bool),
}

fn run(fx: Vec<Fx>) {
    for f in fx {
        match f {
            Fx::Sync => sync_edits(),
            Fx::Focus(i) | Fx::FocusKeep(i) => {
                let select = matches!(f, Fx::Focus(_)) && !field::multiline(i);
                if let Some(h) = with_ui(|ui| ui.edits[i]) {
                    unsafe {
                        SetFocus(h);
                        if select {
                            SendMessageW(h, EM_SETSEL, 0, -1);
                        }
                    }
                }
            }
            Fx::FocusBody => {
                if let Some(b) = with_ui(|ui| ui.body) {
                    unsafe { SetFocus(b) };
                }
            }
            Fx::Save => save(),
            Fx::Try => start_try(),
            Fx::Engine(load) => engine_action(load),
            Fx::Open(what) => open_path(what),
            Fx::PauseHotkey(p) => {
                crate::pause_hotkey(p);
            }
        }
    }
    invalidate_all();
}

fn click(id: Id) {
    let fx = with_ui(|ui| {
        let mut fx = vec![];
        let d = &mut ui.draft;
        match id {
            Id::Nav(i) => {
                ui.page = PAGES[i as usize];
                ui.scroll = 0.0;
                ui.anims.remove(&(Id::Scroll, 0));
                fx.push(Fx::FocusBody);
            }
            Id::Toggle(t) => match t {
                Tg::AutoPopup => d.auto_popup = !d.auto_popup,
                Tg::Autostart => d.autostart = !d.autostart,
                Tg::Preload => d.preload = !d.preload,
                Tg::Log => d.log = !d.log,
                Tg::Mtp => {
                    d.draft_model = if d.draft_model.is_empty() {
                        data::draft_for(&ui.models, &d.model).map(|m| m.path.clone()).unwrap_or_default()
                    } else {
                        String::new()
                    }
                }
            },
            Id::Device(i) => d.gpu_layers = if i == 0 { 99 } else { 0 },
            Id::Model(i) => {
                let list = view::model_choices(ui);
                if let Some(path) = list.get(i as usize).map(|c| c.0.clone()) {
                    let had_draft = !ui.draft.draft_model.is_empty();
                    let new_draft = data::draft_for(&ui.models, &path).map(|m| m.path.clone());
                    ui.draft.model = path;
                    ui.draft.draft_model = if had_draft { new_draft.unwrap_or_default() } else { String::new() };
                }
            }
            Id::Hotkey => {
                ui.recording = !ui.recording;
                fx.push(Fx::FocusBody);
                fx.push(Fx::PauseHotkey(ui.recording));
            }
            Id::ModeItem(i) => {
                ui.sel = Sel::Mode(i as usize);
                fx.push(Fx::Sync);
            }
            Id::BaseItem => {
                ui.sel = Sel::Base;
                fx.push(Fx::Sync);
            }
            Id::AddMode if d.modes.len() < 9 => {
                let key = format!("modo-{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|t| t.as_millis()).unwrap_or(0));
                d.modes.push(data::ModeDraft { key, label: "Novo modo".into(), instruction: String::new() });
                ui.sel = Sel::Mode(d.modes.len() - 1);
                fx.push(Fx::Sync);
                fx.push(Fx::Focus(field::NAME));
            }
            Id::Restore => {
                let (base, modes) = data::default_prompts();
                d.base = base;
                d.modes = modes;
                ui.sel = Sel::Mode(0);
                fx.push(Fx::Sync);
                ui.say("Modos padrão restaurados. Salve para manter.", Tone::Info);
            }
            Id::Up | Id::Down => {
                if let Sel::Mode(i) = ui.sel {
                    let j = if id == Id::Up { i.wrapping_sub(1) } else { i + 1 };
                    if j < d.modes.len() {
                        d.modes.swap(i, j);
                        ui.sel = Sel::Mode(j);
                    }
                }
            }
            Id::Remove => {
                if let Sel::Mode(i) = ui.sel {
                    if d.modes.len() > 1 {
                        let m = d.modes.remove(i);
                        ui.sel = Sel::Mode(i.min(d.modes.len() - 1));
                        fx.push(Fx::Sync);
                        ui.say(format!("Modo “{}” removido. Descartar desfaz.", m.label), Tone::Info);
                    }
                }
            }
            Id::Try => fx.push(Fx::Try),
            Id::Save => fx.push(Fx::Save),
            Id::Discard => {
                ui.draft = ui.saved.clone();
                if let Sel::Mode(i) = ui.sel {
                    if i >= ui.draft.modes.len() {
                        ui.sel = Sel::Mode(0);
                    }
                }
                ui.msg = None;
                fx.push(Fx::Sync);
            }
            Id::Engine => {
                if let Some(st) = ui.status {
                    fx.push(Fx::Engine(st.engine == EngState::Sleeping));
                }
            }
            Id::Field(i) => fx.push(Fx::FocusKeep(i as usize)),
            Id::OpenLog => fx.push(Fx::Open("log")),
            Id::OpenFolder => fx.push(Fx::Open("folder")),
            _ => {}
        }
        fx
    });
    if let Some(fx) = fx {
        run(fx);
    }
}

fn save() {
    let Some(draft) = with_ui(|ui| ui.draft.clone()) else { return };
    if let Err(e) = data::save(&draft) {
        with_ui(|ui| ui.say(e, Tone::Error));
        return;
    }
    let hotkey_ok = crate::reload_config();
    let models = data::models(&crate::config::current().dir);
    with_ui(|ui| {
        let reload = draft.engine_differs(&ui.saved);
        ui.saved = data::load();
        ui.draft = ui.saved.clone();
        ui.models = models;
        if !hotkey_ok {
            ui.say("Salvo, mas o atalho já é usado por outro programa. Escolha outro.", Tone::Warning);
        } else if reload {
            ui.say("Salvo. O modelo está recarregando com as novas opções.", Tone::Success);
        } else {
            ui.say("Configurações salvas.", Tone::Success);
        }
    });
    sync_edits();
    request_status();
}

fn start_try() {
    let Some(job) = with_ui(|ui| {
        if ui.trying {
            return None;
        }
        let Sel::Mode(i) = ui.sel else { return None };
        let m = ui.draft.modes.get(i)?;
        if ui.try_text.trim().is_empty() || m.instruction.trim().is_empty() {
            ui.say("Escreva um texto e a instrução do modo para testar.", Tone::Warning);
            return None;
        }
        ui.trying = true;
        ui.try_out = None;
        Some((ui.body as usize, ui.draft.base.clone(), m.instruction.clone(), ui.try_text.clone()))
    })
    .flatten() else { return };
    sync_edits();
    let (body, base, instruction, text) = job;
    std::thread::spawn(move || {
        let eng = crate::engine::get();
        let result = (|| {
            eng.ensure_started()?;
            if !eng.wait_ready(Duration::from_secs(120)) {
                return Err("O modelo não carregou. Confira o modelo e o motor.".to_string());
            }
            let mode = crate::prompts::Mode { label: "teste".into(), system: format!("{base}\n\n{instruction}") };
            let t = Instant::now();
            let max = (text.chars().count() as u32 / 2 + 160).min(3000);
            let out = eng.complete(
                &crate::prompts::system_for(&mode, &text),
                &crate::prompts::user_message(text.trim()),
                max,
            )?;
            Ok((crate::prompts::clean(&out, &text), t.elapsed().as_millis()))
        })();
        let p = Box::into_raw(Box::new(result));
        if unsafe { PostMessageW(body as HWND, WM_TRY_DONE, 0, p as LPARAM) } == 0 {
            drop(unsafe { Box::from_raw(p) });
        }
    });
}

fn engine_action(load: bool) {
    with_ui(|ui| ui.engine_busy = true);
    if load {
        crate::prewarm();
    } else {
        crate::engine::get().stop();
    }
    with_ui(|ui| ui.engine_busy = false);
    request_status();
}

fn open_path(what: &str) {
    let dir = crate::config::current().dir.clone();
    let (file, args) = match what {
        "log" => ("notepad.exe".to_string(), Some(format!("\"{}\"", dir.join("lapida.log").display()))),
        _ => (dir.display().to_string(), None),
    };
    let args = args.map(|a| wide(&a));
    unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            wide("open").as_ptr(),
            wide(&file).as_ptr(),
            args.as_ref().map_or(std::ptr::null(), |a| a.as_ptr()),
            std::ptr::null(),
            SW_SHOWNORMAL,
        );
    }
}

/// Fecha (pergunta antes, se houver alterações). Devolve false se o usuário cancelou.
fn try_close() -> bool {
    let Some((main, dirty)) = with_ui(|ui| (ui.main, ui.dirty())) else { return true };
    if dirty {
        let r = unsafe {
            MessageBoxW(
                main,
                wide("Você tem alterações não salvas. Salvar antes de fechar?").as_ptr(),
                wide("Lapida").as_ptr(),
                MB_YESNOCANCEL | MB_ICONQUESTION,
            )
        };
        if r == IDCANCEL {
            return false;
        }
        if r == IDYES {
            save();
            if with_ui(|ui| ui.dirty()).unwrap_or(false) {
                return false; // não salvou (erro aparece no rodapé)
            }
        }
    }
    unsafe { DestroyWindow(main) };
    true
}

// ---------- teclado (chamado pelo laço de mensagens do app) ----------

fn hotkey_from_vk(vk: u32) -> Option<String> {
    let down = |k: i32| unsafe { GetKeyState(k) } < 0;
    let mut parts = vec![];
    if down(VK_CONTROL as i32) {
        parts.push("ctrl".to_string());
    }
    if down(VK_MENU as i32) {
        parts.push("alt".into());
    }
    if down(VK_SHIFT as i32) {
        parts.push("shift".into());
    }
    if down(VK_LWIN as i32) || down(VK_RWIN as i32) {
        parts.push("win".into());
    }
    let key = match vk {
        0x41..=0x5A | 0x30..=0x39 => ((vk as u8 as char).to_ascii_lowercase()).to_string(),
        0x70..=0x7B => format!("f{}", vk - 0x6F),
        0x20 => "space".into(),
        0x0D => "enter".into(),
        _ => return None,
    };
    if parts.is_empty() {
        return None;
    }
    parts.push(key);
    Some(parts.join("+"))
}

/// Trata teclas antes do TranslateMessage. Devolve true se a mensagem foi consumida.
pub fn pre_translate(msg: &MSG) -> bool {
    let key_msg = matches!(msg.message, WM_KEYDOWN | WM_SYSKEYDOWN | WM_KEYUP | WM_SYSKEYUP | WM_CHAR | WM_SYSCHAR);
    if !key_msg || !owns(msg.hwnd) {
        return false;
    }
    let vk = msg.wParam as u32;
    let down = matches!(msg.message, WM_KEYDOWN | WM_SYSKEYDOWN);

    // Gravando um atalho: todas as teclas vêm para cá (nem o menu do Alt+Espaço abre).
    if with_ui(|ui| ui.recording).unwrap_or(false) {
        if down {
            if vk == VK_ESCAPE as u32 {
                with_ui(|ui| ui.recording = false);
                run(vec![Fx::PauseHotkey(false)]);
            } else if let Some(combo) = hotkey_from_vk(vk) {
                with_ui(|ui| {
                    ui.draft.hotkey = combo;
                    ui.recording = false;
                });
                run(vec![Fx::PauseHotkey(false)]);
            }
        }
        return true;
    }
    if !down {
        return false;
    }
    let ctrl = unsafe { GetKeyState(VK_CONTROL as i32) } < 0;
    if ctrl && vk == 'S' as u32 {
        if with_ui(|ui| ui.dirty()).unwrap_or(false) {
            save();
            invalidate_all();
        }
        return true;
    }
    if vk == VK_TAB as u32 {
        // Tab percorre os campos de texto visíveis da página (e não insere tabulação).
        let shift = unsafe { GetKeyState(VK_SHIFT as i32) } < 0;
        let next = with_ui(|ui| {
            let order: Vec<usize> = ui.placed.iter().map(|p| p.0).filter(|&i| i != field::OUT).collect();
            if order.is_empty() {
                return None;
            }
            let cur = ui.focus_edit.and_then(|f| order.iter().position(|&i| i == f));
            let n = order.len();
            let idx = match (cur, shift) {
                (None, false) => 0,
                (None, true) => n - 1,
                (Some(c), false) => (c + 1) % n,
                (Some(c), true) => (c + n - 1) % n,
            };
            Some(order[idx])
        })
        .flatten();
        if let Some(i) = next {
            run(vec![Fx::Focus(i)]);
        }
        return true;
    }
    let focus = with_ui(|ui| ui.focus_edit).flatten();
    if ctrl && vk == 'A' as u32 {
        if let Some(i) = focus {
            if let Some(h) = with_ui(|ui| ui.edits[i]) {
                unsafe { SendMessageW(h, EM_SETSEL, 0, -1) };
            }
            return true;
        }
    }
    // Enter num campo de uma linha não faz nada (o EDIT apitaria).
    if vk == VK_RETURN as u32 && focus.is_some_and(|i| !field::multiline(i)) {
        return true;
    }
    if vk == VK_ESCAPE as u32 {
        try_close();
        return true;
    }
    false
}

// ---------- mouse (as duas janelas) ----------

#[derive(Clone, Copy, PartialEq)]
enum Win {
    Main,
    Body,
}

fn pane(ui: &mut Ui, w: Win) -> &mut Pane {
    match w {
        Win::Main => &mut ui.main_pane,
        Win::Body => &mut ui.body_pane,
    }
}

fn hit(ui: &mut Ui, w: Win, x: f32, y: f32) -> Id {
    pane(ui, w).hits.iter().rev().find(|(_, r)| r.contains(x, y)).map(|(id, _)| *id).unwrap_or(Id::None)
}

fn mouse(hwnd: HWND, w: Win, msg: u32, l: LPARAM) {
    let (xp, yp) = ((l & 0xFFFF) as i16 as i32, ((l >> 16) & 0xFFFF) as i16 as i32);
    let action = with_ui(|ui| {
        let (x, y) = (ui.dip(xp), ui.dip(yp));
        let id = hit(ui, w, x, y);
        match msg {
            WM_MOUSEMOVE => {
                if ui.dragging && w == Win::Body {
                    view::slider_drag(ui, x);
                    ui.body_dirty = true;
                    unsafe { InvalidateRect(ui.body, std::ptr::null(), 0) };
                }
                let p = pane(ui, w);
                if !p.tracking {
                    p.tracking = true;
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    unsafe { TrackMouseEvent(&mut tme) };
                }
                if p.hover != id {
                    p.hover = id;
                    if w == Win::Body {
                        ui.body_dirty = true;
                    }
                    unsafe { InvalidateRect(hwnd, std::ptr::null(), 0) };
                }
                None
            }
            WM_LBUTTONDOWN => {
                ui.pressed = id;
                unsafe { SetCapture(hwnd) };
                if id == Id::Slider {
                    ui.dragging = true;
                    view::slider_drag(ui, x);
                }
                if w == Win::Body {
                    ui.body_dirty = true;
                }
                unsafe { InvalidateRect(hwnd, std::ptr::null(), 0) };
                // Clicar fora de um campo tira o foco dele.
                Some((Id::None, w == Win::Body && ui.focus_edit.is_some() && id != Id::Hotkey))
            }
            WM_LBUTTONUP => {
                unsafe { ReleaseCapture() };
                let pressed = std::mem::replace(&mut ui.pressed, Id::None);
                ui.dragging = false;
                if w == Win::Body {
                    ui.body_dirty = true;
                }
                unsafe { InvalidateRect(hwnd, std::ptr::null(), 0) };
                (pressed == id && id != Id::None && id != Id::Slider).then_some((id, false))
            }
            _ => None,
        }
    })
    .flatten();
    match action {
        Some((Id::None, true)) => run(vec![Fx::FocusBody]),
        Some((id, _)) if id != Id::None => click(id),
        _ => {}
    }
}

fn wheel(w: WPARAM) {
    let delta = ((w >> 16) & 0xFFFF) as i16 as f32 / 120.0;
    with_ui(|ui| {
        let view_h = {
            let mut rc = unsafe { std::mem::zeroed() };
            unsafe { GetClientRect(ui.body, &mut rc) };
            ui.dip(rc.bottom)
        };
        let max = (ui.content_h - view_h).max(0.0);
        ui.scroll = (ui.scroll - delta * 64.0).clamp(0.0, max);
        ui.body_dirty = true;
        unsafe { InvalidateRect(ui.body, std::ptr::null(), 0) };
    });
}

fn set_cursor(w: Win) -> bool {
    let cursor = with_ui(|ui| match pane(ui, w).hover {
        Id::None | Id::Scroll => IDC_ARROW,
        Id::Field(_) => IDC_IBEAM,
        _ => IDC_HAND,
    })
    .unwrap_or(IDC_ARROW);
    unsafe { SetCursor(LoadCursorW(std::ptr::null_mut(), cursor)) };
    true
}

// ---------- pintura ----------

fn paint(hwnd: HWND, w: Win) {
    let Some(mut surface) = with_ui(|ui| std::mem::take(&mut pane(ui, w).surface)) else { return };
    let dpi = with_ui(|ui| ui.dpi).unwrap_or(96);
    let mut render_ok = true;
    let mut moved_edits = vec![];
    match w {
        Win::Main => {
            render_ok = surface.render(hwnd, dpi, |c| {
                with_ui(|ui| {
                    let now = Instant::now();
                    let p = pane(ui, Win::Main);
                    ui.dt = p.last_paint.map(|t| now.duration_since(t).as_secs_f32()).unwrap_or(0.016).clamp(0.0, 0.05);
                    pane(ui, Win::Main).last_paint = Some(now);
                    ui.anim_flag = false;
                    view::paint_main(ui, c);
                    let animating = ui.anim_flag || ui.main_status_loading();
                    pane(ui, Win::Main).animating = animating;
                    if animating {
                        unsafe { SetTimer(hwnd, T_ANIM, 15, None) };
                    }
                });
            });
            surface.blit(hwnd);
        }
        Win::Body => {
            let dirty = with_ui(|ui| std::mem::replace(&mut ui.body_dirty, false)).unwrap_or(false);
            let needs = dirty || surface.needs_render(hwnd);
            if needs {
                let mut placed = None;
                render_ok = surface.render(hwnd, dpi, |c| {
                    with_ui(|ui| {
                        let now = Instant::now();
                        let p = pane(ui, Win::Body);
                        ui.dt = p.last_paint.map(|t| now.duration_since(t).as_secs_f32()).unwrap_or(0.016).clamp(0.0, 0.05);
                        pane(ui, Win::Body).last_paint = Some(now);
                        ui.anim_flag = false;
                        placed = Some(view::paint_body(ui, c));
                        let animating = ui.anim_flag || ui.trying || ui.main_status_loading();
                        pane(ui, Win::Body).animating = animating;
                        if animating {
                            unsafe { SetTimer(hwnd, T_ANIM, 15, None) };
                        }
                    });
                });
                if let Some(placed) = placed {
                    let (changed, to_redraw) = place_edits(placed);
                    moved_edits = to_redraw;
                    if changed {
                        // SWP_NOREDRAW não invalida as faixas descobertas: força o BeginPaint a copiá-las agora.
                        unsafe { InvalidateRect(hwnd, std::ptr::null(), 0) };
                    }
                }
            }
            surface.blit(hwnd);
        }
    }
    with_ui(|ui| pane(ui, w).surface = surface);
    for edit in moved_edits {
        unsafe { RedrawWindow(edit, std::ptr::null(), std::ptr::null_mut(), RDW_INVALIDATE | RDW_ERASE | RDW_UPDATENOW) };
    }
    if !render_ok {
        match w {
            Win::Main => unsafe { InvalidateRect(hwnd, std::ptr::null(), 0); },
            Win::Body => invalidate_body(),
        }
    }
}

impl Ui {
    fn main_status_loading(&self) -> bool {
        matches!(self.status, Some(Status { engine: EngState::Loading, .. }))
    }
}

/// Mostra, move ou esconde os campos de texto conforme a página desenhada.
/// Devolve se algum campo mudou de lugar/visibilidade e os EDITs visíveis que precisam repintar.
fn place_edits(placed: Vec<(usize, Rect)>) -> (bool, Vec<HWND>) {
    let Some((edits, prev, focus, body, scale)) = with_ui(|ui| {
        ui.placed = placed.clone();
        (ui.edits, ui.edit_rects, ui.focus_edit, ui.body, ui.dpi as f32 / 96.0)
    }) else { return (false, vec![]) };
    let body_h = unsafe {
        let mut rc = std::mem::zeroed();
        GetClientRect(body, &mut rc);
        rc.bottom - rc.top
    };
    let mut next: [Option<RECT>; field::COUNT] = [None; field::COUNT];
    for (i, r) in &placed {
        let rc = RECT {
            left: (r.x * scale).round() as i32,
            top: (r.y * scale).round() as i32,
            right: (r.r() * scale).round() as i32,
            bottom: (r.b() * scale).round() as i32,
        };
        next[*i] = Some(rc);
    }
    let mut ops: Vec<(usize, Option<RECT>, bool)> = vec![];
    for i in 0..field::COUNT {
        match (prev[i], next[i]) {
            (p, Some(n)) if p.map(|p| (p.left, p.top, p.right, p.bottom)) != Some((n.left, n.top, n.right, n.bottom)) => {
                ops.push((i, Some(n), p.is_none()));
            }
            (Some(_), None) => ops.push((i, None, false)),
            _ => {}
        }
    }
    if ops.is_empty() {
        return (false, vec![]);
    }
    with_ui(|ui| ui.edit_rects = next);
    if ops.iter().any(|(i, nr, _)| nr.is_none() && focus == Some(*i)) {
        unsafe { SetFocus(body) };
    }
    let mut to_redraw = vec![];
    unsafe {
        let mut hdwp = BeginDeferWindowPos(ops.len() as i32);
        for &(i, nr, was_hidden) in &ops {
            let (x, y, w, h, flags) = match nr {
                Some(n) => {
                    if n.bottom > 0 && n.top < body_h {
                        to_redraw.push(edits[i]);
                    }
                    let mut flags = SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOREDRAW;
                    if was_hidden {
                        flags |= SWP_SHOWWINDOW;
                    }
                    (n.left, n.top, n.right - n.left, n.bottom - n.top, flags)
                }
                None => (0, 0, 0, 0, SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_HIDEWINDOW | SWP_NOREDRAW),
            };
            if !hdwp.is_null() {
                hdwp = DeferWindowPos(hdwp, edits[i], std::ptr::null_mut(), x, y, w, h, flags);
            } else {
                SetWindowPos(edits[i], std::ptr::null_mut(), x, y, w, h, flags);
            }
        }
        if !hdwp.is_null() {
            EndDeferWindowPos(hdwp);
        }
    }
    (true, to_redraw)
}

// ---------- procedimentos de janela ----------

unsafe extern "system" fn main_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            paint(hwnd, Win::Main);
            0
        }
        WM_ERASEBKGND => 1,
        WM_SIZE => {
            layout_children();
            0
        }
        WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONUP => {
            mouse(hwnd, Win::Main, msg, l);
            0
        }
        WM_MOUSELEAVE => {
            with_ui(|ui| {
                ui.main_pane.tracking = false;
                ui.main_pane.hover = Id::None;
            });
            InvalidateRect(hwnd, std::ptr::null(), 0);
            0
        }
        WM_MOUSEWHEEL => {
            wheel(w);
            0
        }
        WM_SETCURSOR if (l & 0xFFFF) as u32 == HTCLIENT => set_cursor(Win::Main) as LRESULT,
        WM_TIMER => {
            match w {
                T_ANIM => {
                    KillTimer(hwnd, T_ANIM);
                    InvalidateRect(hwnd, std::ptr::null(), 0);
                }
                T_STATUS => request_status(),
                T_MSG => {
                    KillTimer(hwnd, T_MSG);
                    with_ui(|ui| {
                        if ui.msg.as_ref().is_some_and(|m| matches!(m.1, Tone::Success | Tone::Info)) {
                            ui.msg = None;
                        }
                    });
                    InvalidateRect(hwnd, std::ptr::null(), 0);
                }
                _ => {}
            }
            0
        }
        WM_STATUS => {
            let st = *Box::from_raw(l as *mut Status);
            with_ui(|ui| {
                ui.status = Some(st);
                ui.status_pending = false;
            });
            InvalidateRect(hwnd, std::ptr::null(), 0);
            0
        }
        WM_ACTIVATE => {
            // Foco volta para a página ao reativar a janela (teclas e rolagem funcionam).
            if (w & 0xFFFF) != 0 {
                if let Some((body, focus)) = with_ui(|ui| (ui.body, ui.focus_edit.map(|i| ui.edits[i]))) {
                    SetFocus(focus.unwrap_or(body));
                }
            }
            0
        }
        WM_DPICHANGED => {
            let dpi = (w & 0xFFFF) as u32;
            with_ui(|ui| {
                ui.dpi = dpi;
                ui.edit_rects = [None; field::COUNT];
            });
            let r = &*(l as *const RECT);
            SetWindowPos(hwnd, std::ptr::null_mut(), r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
            apply_fonts();
            layout_children();
            invalidate_all();
            0
        }
        WM_SETTINGCHANGE => {
            let dark = system_dark();
            let changed = with_ui(|ui| {
                let c = ui.dark != dark;
                ui.dark = dark;
                ui.th = if dark { Theme::dark() } else { Theme::light() };
                c
            })
            .unwrap_or(false);
            if changed {
                let on: i32 = dark as i32;
                DwmSetWindowAttribute(hwnd, 20, &on as *const _ as _, 4);
                set_edit_colors();
                invalidate_all();
                if let Some(edits) = with_ui(|ui| ui.edits) {
                    for e in edits {
                        InvalidateRect(e, std::ptr::null(), 1);
                    }
                }
            }
            0
        }
        WM_CLOSE => {
            try_close();
            0
        }
        WM_DESTROY => {
            let paused = with_ui(|ui| ui.recording).unwrap_or(false);
            if paused {
                crate::pause_hotkey(false);
            }
            let font = with_ui(|ui| ui.edit_font);
            UI.with_borrow_mut(|u| *u = None);
            if let Some(f) = font {
                DeleteObject(f);
            }
            let (_, _, b1, _, b2) = EDIT_COLORS.replace((0, 0, std::ptr::null_mut(), 0, std::ptr::null_mut()));
            if !b1.is_null() {
                DeleteObject(b1);
                DeleteObject(b2);
            }
            gfx::release();
            // Devolve ao Windows a memória que a janela usou: o app volta a ficar leve.
            windows_sys::Win32::System::Threading::SetProcessWorkingSetSize(
                windows_sys::Win32::System::Threading::GetCurrentProcess(),
                usize::MAX,
                usize::MAX,
            );
            crate::log("configurações fechadas");
            0
        }
        _ => DefWindowProcW(hwnd, msg, w, l),
    }
}

unsafe extern "system" fn body_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            paint(hwnd, Win::Body);
            0
        }
        WM_ERASEBKGND => 1,
        WM_SIZE => {
            invalidate_body();
            0
        }
        WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONUP => {
            mouse(hwnd, Win::Body, msg, l);
            0
        }
        WM_MOUSELEAVE => {
            with_ui(|ui| {
                ui.body_pane.tracking = false;
                if !ui.dragging {
                    ui.body_pane.hover = Id::None;
                }
                ui.body_dirty = true;
            });
            InvalidateRect(hwnd, std::ptr::null(), 0);
            0
        }
        WM_MOUSEWHEEL => {
            wheel(w);
            0
        }
        WM_SETCURSOR if (l & 0xFFFF) as u32 == HTCLIENT && w as HWND == hwnd => set_cursor(Win::Body) as LRESULT,
        WM_TIMER if w == T_ANIM => {
            KillTimer(hwnd, T_ANIM);
            invalidate_body();
            0
        }
        WM_KILLFOCUS => {
            // Perdeu o foco no meio da gravação do atalho: cancela e devolve o atalho.
            let was = with_ui(|ui| std::mem::replace(&mut ui.recording, false)).unwrap_or(false);
            if was {
                crate::pause_hotkey(false);
                invalidate_body();
            }
            0
        }
        WM_TRY_DONE => {
            let r = *Box::from_raw(l as *mut Result<(String, u128), String>);
            let err = r.as_ref().err().cloned();
            with_ui(|ui| {
                ui.trying = false;
                ui.try_out = Some(r);
                if let Some(e) = &err {
                    ui.say(format!("O teste falhou: {e}"), Tone::Error);
                }
            });
            sync_edits();
            request_status();
            invalidate_all();
            0
        }
        WM_COMMAND => {
            let code = ((w >> 16) & 0xFFFF) as u32;
            let idx = (w & 0xFFFF).wrapping_sub(100);
            if idx < field::COUNT {
                match code {
                    EN_CHANGE if !SYNCING.get() => {
                        let text = get_text(l as HWND);
                        with_ui(|ui| view::edit_changed(ui, idx, text));
                        invalidate_all();
                    }
                    EN_SETFOCUS => {
                        with_ui(|ui| ui.focus_edit = Some(idx));
                        invalidate_body();
                    }
                    EN_KILLFOCUS => {
                        with_ui(|ui| {
                            if ui.focus_edit == Some(idx) {
                                ui.focus_edit = None;
                            }
                        });
                        invalidate_body();
                    }
                    _ => {}
                }
            }
            0
        }
        WM_CTLCOLOREDIT | WM_CTLCOLORSTATIC => {
            let (text, bg, brush, out_bg, out_brush) = EDIT_COLORS.get();
            let readonly = msg == WM_CTLCOLORSTATIC;
            SetTextColor(w as HDC, text);
            SetBkColor(w as HDC, if readonly { out_bg } else { bg });
            (if readonly { out_brush } else { brush }) as LRESULT
        }
        _ => DefWindowProcW(hwnd, msg, w, l),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn srgb_to_lin(c: f32) -> f32 {
        if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    }

    fn over(fg: Color, bg: Color) -> Color {
        let a = fg.3.clamp(0.0, 1.0);
        Color(
            bg.0 * (1.0 - a) + fg.0 * a,
            bg.1 * (1.0 - a) + fg.1 * a,
            bg.2 * (1.0 - a) + fg.2 * a,
            1.0,
        )
    }

    fn lum(c: Color) -> f32 {
        0.2126 * srgb_to_lin(c.0) + 0.7152 * srgb_to_lin(c.1) + 0.0722 * srgb_to_lin(c.2)
    }

    fn contrast(fg: Color, bg: Color) -> f32 {
        let l1 = lum(over(fg, bg));
        let l2 = lum(bg);
        (l1.max(l2) + 0.05) / (l1.min(l2) + 0.05)
    }

    fn from_colorref(cr: u32) -> Color {
        Color::rgba((cr & 0xff) as u8, ((cr >> 8) & 0xff) as u8, ((cr >> 16) & 0xff) as u8, 1.0)
    }

    fn assert_theme_aaa(name: &str, th: Theme, dark: bool) {
        let white = Color::hex(0xffffff);
        let fill = over(th.fill, th.bg);
        let fill_down = over(th.fill.alpha(1.6), th.bg);
        let fill2 = over(th.fill2, th.bg);
        let fill3 = over(th.fill3, th.bg);
        let fill2_on_fill3 = over(th.fill2, fill3);
        let sel_model = over(th.primary_bg.alpha(0.6), th.bg);
        let seg_thumb = if dark { Color::hex(0x3a3a3a) } else { th.bg };

        let edit_text = from_colorref(th.text.colorref(th.bg));
        let edit_bg = from_colorref(th.bg.colorref(th.bg));
        let edit_out_bg = from_colorref(th.fill3.colorref(th.bg));

        let pairs = [
            ("text on bg", th.text, th.bg),
            ("text on layout", th.text, th.layout),
            ("text on fill", th.text, fill),
            ("text on fill*1.6", th.text, fill_down),
            ("text on fill2", th.text, fill2),
            ("text on fill3", th.text, fill3),
            ("text on seg_thumb", th.text, seg_thumb),
            ("text on sel_model", th.text, sel_model),
            ("text2 on bg", th.text2, th.bg),
            ("text2 on layout", th.text2, th.layout),
            ("text2 on fill2", th.text2, fill2),
            ("text3 on bg", th.text3, th.bg),
            ("text3 on layout", th.text3, th.layout),
            ("text3 on fill2", th.text3, fill2),
            ("text3 on fill3", th.text3, fill3),
            ("text3 on sel_model", th.text3, sel_model),
            ("text_dis on bg", th.text_dis, th.bg),
            ("text_dis on fill2", th.text_dis, fill2),
            ("text_dis on fill2/fill3", th.text_dis, fill2_on_fill3),
            ("WHITE on primary", white, th.primary),
            ("WHITE on primary_hover", white, th.primary_hover),
            ("WHITE on primary_active", white, th.primary_active),
            ("primary_text on bg", th.primary_text, th.bg),
            ("primary_text on fill2", th.primary_text, fill2),
            ("primary_text on primary_bg", th.primary_text, th.primary_bg),
            ("primary_text_hover on bg", th.primary_text_hover, th.bg),
            ("primary_text_active on bg", th.primary_text_active, th.bg),
            ("success on bg", th.success, th.bg),
            ("warning on bg", th.warning, th.bg),
            ("error on bg", th.error, th.bg),
            ("error on error_bg", th.error, th.error_bg),
            ("EDIT text on bg", edit_text, edit_bg),
            ("EDIT text on out_bg", edit_text, edit_out_bg),
        ];

        for (label, fg, bg) in pairs {
            let ratio = contrast(fg, bg);
            assert!(ratio >= 7.0, "{name} {label} contrast {ratio:.2}:1 < 7.0:1 (AAA)");
        }
    }

    #[test]
    fn themes_meet_wcag_aaa() {
        assert_theme_aaa("light", Theme::light(), false);
        assert_theme_aaa("dark", Theme::dark(), true);
    }
}
