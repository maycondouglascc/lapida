//! Hooks globais de mouse e teclado. Só leem estado e postam mensagens: nada pesado aqui,
//! senão o Windows atrasa o mouse do sistema inteiro.

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicIsize, Ordering::Relaxed};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// Marca os eventos de teclado que o próprio app injeta (Ctrl+C / Ctrl+V).
pub const INJECT_TAG: usize = 0x4C41_5044; // "LAPD"

pub const WM_SELECTED: u32 = WM_APP + 1; // lparam = ponto (x,y) empacotado
pub const WM_DISMISS: u32 = WM_APP + 2;
pub const WM_KEYCMD: u32 = WM_APP + 3; // wparam = 0..4 (modo) ou 99 (Esc)

pub static MAIN_HWND: AtomicIsize = AtomicIsize::new(0);
pub static VISIBLE: AtomicBool = AtomicBool::new(false);
pub static BUSY: AtomicBool = AtomicBool::new(false);
pub static LOADING: AtomicBool = AtomicBool::new(false);
pub static POPUP_HWND: AtomicIsize = AtomicIsize::new(0);
pub static KEYBOARD_MODE: AtomicBool = AtomicBool::new(false);
pub static AUTO_POPUP: AtomicBool = AtomicBool::new(true);
pub static MODE_COUNT: AtomicI32 = AtomicI32::new(5);
pub static RECT: [AtomicI32; 4] = [AtomicI32::new(0), AtomicI32::new(0), AtomicI32::new(0), AtomicI32::new(0)];

thread_local! {
    static DOWN: Cell<(POINT, u32, bool, u32)> = const { Cell::new((POINT { x: 0, y: 0 }, 0, false, 0)) }; // ponto, tempo, ibeam, cliques
    static IBEAM: Cell<HCURSOR> = const { Cell::new(std::ptr::null_mut()) };
}

pub fn pack(p: POINT) -> LPARAM {
    ((p.y as u32 as u64) << 32 | p.x as u32 as u64) as LPARAM
}

pub fn unpack(l: LPARAM) -> POINT {
    POINT { x: l as u64 as u32 as i32, y: (l as u64 >> 32) as u32 as i32 }
}

fn post(msg: u32, w: WPARAM, l: LPARAM) {
    unsafe { PostMessageW(MAIN_HWND.load(Relaxed) as HWND, msg, w, l) };
}

fn in_popup(p: POINT) -> bool {
    VISIBLE.load(Relaxed)
        && p.x >= RECT[0].load(Relaxed)
        && p.y >= RECT[1].load(Relaxed)
        && p.x < RECT[2].load(Relaxed)
        && p.y < RECT[3].load(Relaxed)
}

fn cursor_is_ibeam() -> bool {
    unsafe {
        let mut ci: CURSORINFO = std::mem::zeroed();
        ci.cbSize = std::mem::size_of::<CURSORINFO>() as u32;
        GetCursorInfo(&mut ci) != 0 && !ci.hCursor.is_null() && ci.hCursor == IBEAM.get()
    }
}

unsafe extern "system" fn mouse_proc(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let ms = &*(l as *const MSLLHOOKSTRUCT);
        let injected = ms.flags & LLMHF_INJECTED != 0;
        let p = ms.pt;
        let visible = VISIBLE.load(Relaxed);
        let busy = BUSY.load(Relaxed);
        match w as u32 {
            WM_LBUTTONDOWN if !injected => {
                if visible && !busy && !in_popup(p) {
                    post(WM_DISMISS, 0, 0);
                }
                let (lp, lt, _, clicks) = DOWN.get();
                let dbl = ms.time.wrapping_sub(lt) <= GetDoubleClickTime()
                    && (p.x - lp.x).abs() <= GetSystemMetrics(SM_CXDOUBLECLK)
                    && (p.y - lp.y).abs() <= GetSystemMetrics(SM_CYDOUBLECLK);
                DOWN.set((p, ms.time, cursor_is_ibeam(), if dbl { clicks + 1 } else { 1 }));
            }
            WM_LBUTTONUP if !injected && !in_popup(p) && AUTO_POPUP.load(Relaxed) && !busy => {
                let (dp, _, ibeam, clicks) = DOWN.get();
                let dragged = (p.x - dp.x).abs() + (p.y - dp.y).abs() >= 8;
                if ibeam && (dragged || clicks >= 2) {
                    post(WM_SELECTED, 0, pack(p));
                }
            }
            WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_MOUSEWHEEL | WM_MOUSEHWHEEL
                if visible && !busy && !in_popup(p) =>
            {
                post(WM_DISMISS, 0, 0);
            }
            _ => {}
        }
    }
    CallNextHookEx(std::ptr::null_mut(), code, w, l)
}

unsafe extern "system" fn keyboard_proc(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 && VISIBLE.load(Relaxed) {
        let k = &*(l as *const KBDLLHOOKSTRUCT);
        let down = matches!(w as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
        if down && k.dwExtraInfo != INJECT_TAG {
            let vk = k.vkCode as u16;
            let busy = BUSY.load(Relaxed);
            let kb = KEYBOARD_MODE.load(Relaxed);
            let digit = match vk {
                0x31..=0x39 => Some((vk - 0x31) as i32),
                VK_NUMPAD1..=VK_NUMPAD9 => Some((vk - VK_NUMPAD1) as i32),
                _ => None,
            };
            match vk {
                VK_SHIFT | VK_CONTROL | VK_MENU | VK_LSHIFT | VK_RSHIFT | VK_LCONTROL | VK_RCONTROL
                | VK_LMENU | VK_RMENU | VK_LWIN | VK_RWIN => {}
                VK_ESCAPE => {
                    post(WM_KEYCMD, 99, 0);
                    if busy || kb {
                        return 1;
                    }
                }
                _ if digit.is_some_and(|d| d < MODE_COUNT.load(Relaxed)) && kb && !busy => {
                    post(WM_KEYCMD, digit.unwrap() as usize, 0);
                    return 1;
                }
                _ if !busy => post(WM_DISMISS, 0, 0),
                _ => {}
            }
        }
    }
    CallNextHookEx(std::ptr::null_mut(), code, w, l)
}

pub fn install(main: HWND) {
    MAIN_HWND.store(main as isize, Relaxed);
    unsafe {
        IBEAM.set(LoadCursorW(std::ptr::null_mut(), IDC_IBEAM));
        let hinst = windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(std::ptr::null());
        SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), hinst, 0);
        SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_proc), hinst, 0);
    }
}
