#![windows_subsystem = "windows"]
//! Lapida: selecione um texto, escolha um modo, e o modelo local reescreve no lugar.

mod config;
mod engine;
mod hooks;
mod popup;
mod prompts;
mod selection;
mod settings;

use std::io::Write as _;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Arc;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::Registry::*;
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::HiDpi::SetProcessDpiAwarenessContext;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{RegisterHotKey, UnregisterHotKey};
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const WM_TRAY: u32 = WM_APP + 10;
const WM_JOB_DONE: u32 = WM_APP + 11; // lparam = Box<Option<String>> (mensagem)
const T_SHOW: usize = 10;
const T_IDLE: usize = 11;
const ID_HOTKEY: i32 = 1;
const MENU_AUTOSTART: usize = 2;
const MENU_CONFIG: usize = 3;
const MENU_EXIT: usize = 4;
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

static CANCELLED: AtomicBool = AtomicBool::new(false);

struct State {
    pending_anchor: POINT,
    target: HWND,
    taskbar_created: u32,
}
static mut STATE: State = State {
    pending_anchor: POINT { x: 0, y: 0 },
    target: std::ptr::null_mut(),
    taskbar_created: 0,
};

#[allow(static_mut_refs)]
fn state() -> &'static mut State {
    // Só a thread principal (UI) acessa.
    unsafe { &mut STATE }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

pub fn log(line: &str) {
    let cfg = config::current();
    if cfg.log {
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(cfg.dir.join("lapida.log")) {
            let _ = writeln!(f, "{line}");
        }
    }
}

// ---------- trabalho de formatação (thread separada) ----------

fn run_job(mode: usize, target: usize) {
    let t0 = Instant::now();
    let saved = selection::save();
    let finish = |msg: Option<&str>| {
        let b = Box::new(msg.map(str::to_string));
        unsafe {
            PostMessageW(hooks::MAIN_HWND.load(Relaxed) as HWND, WM_JOB_DONE, 0, Box::into_raw(b) as LPARAM);
        }
    };
    let Some(text) = selection::copy_selection() else {
        log("nada copiado");
        selection::restore(&saved);
        return finish(Some("Nenhum texto selecionado"));
    };
    let t_copy = t0.elapsed();
    let eng = engine::get();
    if let Err(e) = eng.ensure_started() {
        selection::restore(&saved);
        return finish(Some(&e));
    }
    let cold = !eng.ready_now();
    if cold {
        hooks::LOADING.store(true, Relaxed);
        unsafe { InvalidateRect(hooks::POPUP_HWND.load(Relaxed) as HWND, std::ptr::null(), 0) };
    }
    let ready = eng.wait_ready(Duration::from_secs(90));
    hooks::LOADING.store(false, Relaxed);
    if !ready {
        selection::restore(&saved);
        return finish(Some("O motor não respondeu. Veja o lapida.ini"));
    }
    let t_ready = t0.elapsed();
    if CANCELLED.load(Relaxed) {
        selection::restore(&saved);
        return finish(None);
    }
    let modes = prompts::current();
    let Some(m) = modes.get(mode) else {
        selection::restore(&saved);
        return finish(None);
    };
    let chars = text.chars().count() as u32;
    let max_tokens = (chars / 2 + 160).min(3000);
    let result = eng.complete(&prompts::system_for(m, &text), &prompts::user_message(text.trim()), max_tokens);
    let t_gen = t0.elapsed();
    if CANCELLED.load(Relaxed) {
        selection::restore(&saved);
        return finish(None);
    }
    let out = match result {
        Ok(o) => prompts::clean(&o, &text),
        Err(e) => {
            log(&format!("erro: {e}"));
            selection::restore(&saved);
            return finish(Some(&e));
        }
    };
    if out.is_empty() {
        selection::restore(&saved);
        return finish(Some("O modelo não devolveu texto"));
    }
    // Mantém o espaço/quebra de linha que vinha no fim da seleção.
    let tail = &text[text.trim_end().len()..];
    let out = format!("{out}{tail}");
    if selection::foreground() as usize == target {
        selection::set_text(&out, true);
        selection::paste();
        std::thread::sleep(Duration::from_millis(450)); // dá tempo do app ler antes de restaurar
        selection::restore(&saved);
        finish(None);
    } else {
        log(&format!("janela mudou: alvo={target:#x} agora={:#x}", selection::foreground() as usize));
        selection::set_text(&out, false);
        finish(Some("Copiado para área de transferência"));
    }
    log(&format!(
        "modo={} chars={} copia={}ms pronto={}ms geracao={}ms total={}ms",
        m.label, chars, t_copy.as_millis(), t_ready.as_millis(),
        (t_gen - t_ready).as_millis(), t0.elapsed().as_millis()
    ));
}

fn start_job(mode: usize) {
    if hooks::BUSY.swap(true, Relaxed) {
        return;
    }
    CANCELLED.store(false, Relaxed);
    popup::set_busy();
    let target = state().target as usize;
    std::thread::spawn(move || run_job(mode, target));
}

pub fn prewarm() {
    std::thread::spawn(|| {
        let _ = engine::get().ensure_started();
    });
}

fn show_popup(anchor: POINT, keyboard: bool) {
    let st = state();
    st.target = unsafe { GetForegroundWindow() };
    log(&format!("caixinha ({}) em {},{}", if keyboard { "atalho" } else { "mouse" }, anchor.x, anchor.y));
    popup::show(anchor, keyboard);
    prewarm();
}

// ---------- bandeja ----------

/// Ícone do app (gerado uma vez e reaproveitado na bandeja e na janela de configurações).
pub fn app_icon() -> HICON {
    static ICON: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *ICON.get_or_init(|| make_icon() as usize) as HICON
}

fn make_icon() -> HICON {
    // Quadrado arredondado lilás com três linhas brancas (texto "lapidado").
    const N: i32 = 32;
    let mut px = vec![0u32; (N * N) as usize];
    for y in 0..N {
        for x in 0..N {
            let (cx, cy) = ((x as f32 - 15.5).abs(), (y as f32 - 15.5).abs());
            let r = 7.0;
            let (dx, dy) = ((cx - (16.0 - r)).max(0.0), (cy - (16.0 - r)).max(0.0));
            let d = (dx * dx + dy * dy).sqrt();
            let a = (r + 0.5 - d).clamp(0.0, 1.0);
            if a <= 0.0 {
                continue;
            }
            let white = |y0: i32, x1: i32| y >= y0 && y < y0 + 3 && x >= 8 && x < x1;
            let (r8, g8, b8) = if white(9, 25) || white(15, 22) || white(21, 18) {
                (255.0, 255.0, 255.0)
            } else {
                (124.0, 92.0, 255.0)
            };
            let a8 = a * 255.0;
            // BGRA pré-multiplicado
            px[(y * N + x) as usize] = ((a8 as u32) << 24)
                | (((r8 * a) as u32) << 16)
                | (((g8 * a) as u32) << 8)
                | ((b8 * a) as u32);
        }
    }
    unsafe {
        let mut bi: BITMAPINFO = std::mem::zeroed();
        bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bi.bmiHeader.biWidth = N;
        bi.bmiHeader.biHeight = -N;
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32;
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let color = CreateDIBSection(std::ptr::null_mut(), &bi, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
        std::ptr::copy_nonoverlapping(px.as_ptr(), bits as *mut u32, px.len());
        let mask = CreateBitmap(N, N, 1, 1, std::ptr::null());
        let ii = ICONINFO { fIcon: 1, xHotspot: 0, yHotspot: 0, hbmMask: mask, hbmColor: color };
        let icon = CreateIconIndirect(&ii);
        DeleteObject(color);
        DeleteObject(mask);
        icon
    }
}

fn tray_add(hwnd: HWND) {
    unsafe {
        let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = hwnd;
        nid.uID = 1;
        nid.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
        nid.uCallbackMessage = WM_TRAY;
        nid.hIcon = app_icon();
        let tip: Vec<u16> = "Lapida: selecione um texto para formatar".encode_utf16().collect();
        nid.szTip[..tip.len()].copy_from_slice(&tip);
        Shell_NotifyIconW(NIM_ADD, &nid);
    }
}

fn tray_remove(hwnd: HWND) {
    unsafe {
        let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = hwnd;
        nid.uID = 1;
        Shell_NotifyIconW(NIM_DELETE, &nid);
    }
}

pub fn autostart_enabled() -> bool {
    unsafe {
        RegGetValueW(HKEY_CURRENT_USER, wide(RUN_KEY).as_ptr(), wide("Lapida").as_ptr(), RRF_RT_REG_SZ,
            std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut()) == 0
    }
}

pub fn set_autostart(on: bool) {
    unsafe {
        let mut key: HKEY = std::ptr::null_mut();
        if RegOpenKeyExW(HKEY_CURRENT_USER, wide(RUN_KEY).as_ptr(), 0, KEY_SET_VALUE, &mut key) != 0 {
            return;
        }
        if on {
            let exe = std::env::current_exe().unwrap();
            let v = wide(&format!("\"{}\"", exe.display()));
            RegSetValueExW(key, wide("Lapida").as_ptr(), 0, REG_SZ, v.as_ptr() as *const u8, (v.len() * 2) as u32);
        } else {
            RegDeleteValueW(key, wide("Lapida").as_ptr());
        }
        RegCloseKey(key);
    }
}

fn tray_menu(hwnd: HWND) {
    unsafe {
        let menu = CreatePopupMenu();
        let status = if engine::get().is_running() { "Lapida · modelo carregado" } else { "Lapida · modelo em repouso" };
        AppendMenuW(menu, MF_STRING | MF_GRAYED, 1, wide(status).as_ptr());
        AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
        AppendMenuW(menu, MF_STRING | MF_DEFAULT, MENU_CONFIG, wide("Configurações…").as_ptr());
        AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
        let check = if autostart_enabled() { MF_CHECKED } else { MF_UNCHECKED };
        AppendMenuW(menu, MF_STRING | check, MENU_AUTOSTART, wide("Iniciar com o Windows").as_ptr());
        AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
        AppendMenuW(menu, MF_STRING, MENU_EXIT, wide("Sair").as_ptr());
        let mut pt = POINT { x: 0, y: 0 };
        GetCursorPos(&mut pt);
        SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN, pt.x, pt.y, 0, hwnd, std::ptr::null()) as usize;
        DestroyMenu(menu);
        match cmd {
            MENU_AUTOSTART => set_autostart(!autostart_enabled()),
            MENU_CONFIG => settings::open(),
            MENU_EXIT => {
                DestroyWindow(hwnd);
            }
            _ => {}
        };
    }
}

// ---------- configuração a quente ----------

static mut HOTKEY_PAUSED: bool = false;

unsafe fn register_hotkey(hwnd: HWND) -> bool {
    UnregisterHotKey(hwnd, ID_HOTKEY);
    if HOTKEY_PAUSED {
        return true;
    }
    let cfg = config::current();
    RegisterHotKey(hwnd, ID_HOTKEY, cfg.hotkey_mods | 0x4000 /* MOD_NOREPEAT */, cfg.hotkey_vk) != 0
}

/// Relê a configuração e aplica tudo sem reiniciar o app. Só o motor reinicia, e só se mudou.
unsafe fn apply_config(hwnd: HWND) -> bool {
    let cfg = Arc::new(config::Config::load());
    config::set(cfg.clone());
    prompts::set(prompts::load(&cfg.dir));
    popup::set_labels(prompts::current().iter().map(|m| m.label.clone()).collect());
    hooks::AUTO_POPUP.store(cfg.auto_popup, Relaxed);
    let ok = register_hotkey(hwnd);
    if engine::get().reconfigure(&cfg) && cfg.preload {
        prewarm();
    }
    log("configuração aplicada");
    ok
}

fn main_hwnd() -> HWND {
    hooks::MAIN_HWND.load(Relaxed) as HWND
}

/// Aplica o lapida.ini e os modos recém-gravados. Devolve false se o atalho não registrou.
pub fn reload_config() -> bool {
    unsafe { apply_config(main_hwnd()) }
}

/// Suspende o atalho global enquanto a tela grava um atalho novo (true) ou o devolve (false).
pub fn pause_hotkey(paused: bool) -> bool {
    unsafe {
        HOTKEY_PAUSED = paused;
        register_hotkey(main_hwnd())
    }
}

// ---------- janela principal (invisível) ----------

unsafe extern "system" fn main_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let st = state();
    match msg {
        hooks::WM_SELECTED => {
            if !hooks::BUSY.load(Relaxed) && !settings::owns(GetForegroundWindow()) {
                st.pending_anchor = hooks::unpack(l);
                SetTimer(hwnd, T_SHOW, 90, None); // espera o app concluir a seleção
            }
        }
        hooks::WM_DISMISS => {
            KillTimer(hwnd, T_SHOW);
            if popup::is_visible() && !hooks::BUSY.load(Relaxed) {
                popup::hide();
            }
        }
        hooks::WM_KEYCMD => {
            if w == 99 {
                KillTimer(hwnd, T_SHOW);
                if hooks::BUSY.load(Relaxed) {
                    CANCELLED.store(true, Relaxed);
                    engine::get().cancel();
                    popup::message("Cancelado", 700);
                } else {
                    popup::hide();
                }
            } else {
                start_job(w);
            }
        }
        popup::WM_CLICKED => start_job(w),
        WM_HOTKEY if w as i32 == ID_HOTKEY => {
            if !hooks::BUSY.load(Relaxed) {
                show_popup(popup::caret_or_cursor(), true);
            }
        }
        WM_JOB_DONE => {
            let m = Box::from_raw(l as *mut Option<String>);
            hooks::BUSY.store(false, Relaxed);
            match *m {
                Some(text) => popup::message(&text, 2500),
                None => popup::hide(),
            }
        }
        WM_TIMER => match w {
            T_SHOW => {
                KillTimer(hwnd, T_SHOW);
                show_popup(st.pending_anchor, false);
            }
            T_IDLE => engine::get().stop_if_idle(),
            _ => {}
        },
        WM_TRAY => {
            let ev = (l & 0xFFFF) as u32;
            if ev == WM_LBUTTONUP {
                settings::open();
            } else if ev == WM_RBUTTONUP || ev == WM_CONTEXTMENU {
                tray_menu(hwnd);
            }
        }
        WM_DESTROY => {
            tray_remove(hwnd);
            engine::get().stop();
            PostQuitMessage(0);
        }
        _ if msg == st.taskbar_created && msg != 0 => tray_add(hwnd),
        _ => return DefWindowProcW(hwnd, msg, w, l),
    }
    0
}

/// `lapida.exe --selftest`: roda bench/samples.txt em todos os modos e grava selftest.md.
fn selftest(cfg: &config::Config, modes: &[prompts::Mode]) {
    let eng = engine::get();
    let t0 = Instant::now();
    let mut out = String::new();
    if eng.ensure_started().is_err() || !eng.wait_ready(Duration::from_secs(120)) {
        let _ = std::fs::write(cfg.dir.join("selftest.md"), "motor não iniciou\n");
        return;
    }
    out += &format!("carregamento: {} ms\n\n", t0.elapsed().as_millis());
    let samples = std::fs::read_to_string(cfg.dir.join("bench").join("samples.txt")).unwrap_or_default();
    for (i, s) in samples.split("---").map(str::trim).filter(|s| !s.is_empty()).enumerate() {
        for m in modes {
            let t = Instant::now();
            let r = eng.complete(&prompts::system_for(m, s), &prompts::user_message(s), (s.chars().count() as u32 / 2 + 160).min(3000));
            let text = r.map(|o| prompts::clean(&o, s)).unwrap_or_else(|e| format!("ERRO: {e}"));
            out += &format!("## s{} {} ({} ms)\n{}\n\n", i + 1, m.label, t.elapsed().as_millis(), text);
        }
    }
    eng.stop();
    let _ = std::fs::write(cfg.dir.join("selftest.md"), out);
}

fn main() {
    unsafe {
        CreateMutexW(std::ptr::null(), 1, wide("Local\\LapidaSingleton").as_ptr());
        if GetLastError() == ERROR_ALREADY_EXISTS {
            // Já está rodando: abrir o exe de novo mostra as configurações.
            let main = FindWindowW(wide("LapidaMain").as_ptr(), std::ptr::null());
            if !main.is_null() {
                AllowSetForegroundWindow(ASFW_ANY);
                PostMessageW(main, WM_TRAY, 0, WM_LBUTTONUP as LPARAM);
            }
            return;
        }
        SetProcessDpiAwarenessContext(windows_sys::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    config::set(Arc::new(config::Config::load()));
    let cfg = config::current();
    prompts::set(prompts::load(&cfg.dir));
    let modes = prompts::current();
    engine::init(&cfg);
    match std::env::args().nth(1).as_deref() {
        Some("--selftest") => return selftest(&cfg, &modes),
        _ => {}
    }
    let open_settings = std::env::args().any(|a| a == "--settings");
    hooks::AUTO_POPUP.store(cfg.auto_popup, Relaxed);

    unsafe {
        let hinst = windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(std::ptr::null());
        let class = wide("LapidaMain");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(main_proc),
            hInstance: hinst,
            lpszClassName: class.as_ptr(),
            ..std::mem::zeroed()
        };
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(WS_EX_TOOLWINDOW, class.as_ptr(), wide("Lapida").as_ptr(), WS_POPUP,
            0, 0, 0, 0, std::ptr::null_mut(), std::ptr::null_mut(), hinst, std::ptr::null());
        state().taskbar_created = RegisterWindowMessageW(wide("TaskbarCreated").as_ptr());
        popup::create(modes.iter().map(|m| m.label.clone()).collect());
        hooks::install(hwnd);
        if !register_hotkey(hwnd) {
            log("aviso: atalho já usado por outro programa");
        }
        log("iniciado");
        tray_add(hwnd);
        if open_settings {
            settings::open();
        }
        SetTimer(hwnd, T_IDLE, 30_000, None);
        if cfg.preload {
            prewarm();
        }

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            if settings::pre_translate(&msg) {
                continue;
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}
