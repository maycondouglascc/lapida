//! Captura a seleção (Ctrl+C) e cola o resultado (Ctrl+V), preservando a área de transferência.

use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::System::DataExchange::*;
use windows_sys::Win32::System::Memory::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;

const CF_UNICODETEXT: u32 = 13;
// Formatos que não são HGLOBAL (handles GDI etc.): não dá para copiar os bytes.
const SKIP: [u32; 8] = [2, 3, 9, 14, 0x0080, 0x0082, 0x0083, 0x008E]; // BITMAP, METAFILEPICT, PALETTE, ENHMETAFILE, OWNERDISPLAY, DSPBITMAP, DSPMETAFILEPICT, DSPENHMETAFILE

pub struct Saved(Vec<(u32, Vec<u8>)>);

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn open_clipboard() -> bool {
    for _ in 0..20 {
        if unsafe { OpenClipboard(std::ptr::null_mut()) } != 0 {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}

pub fn save() -> Saved {
    let mut items = Vec::new();
    if !open_clipboard() {
        return Saved(items);
    }
    unsafe {
        let mut fmt = EnumClipboardFormats(0);
        while fmt != 0 {
            if !SKIP.contains(&fmt) {
                let h = GetClipboardData(fmt);
                if !h.is_null() {
                    let size = GlobalSize(h);
                    let p = GlobalLock(h) as *const u8;
                    if !p.is_null() && size > 0 && size < 64 * 1024 * 1024 {
                        items.push((fmt, std::slice::from_raw_parts(p, size).to_vec()));
                    }
                    if !p.is_null() {
                        GlobalUnlock(h);
                    }
                }
            }
            fmt = EnumClipboardFormats(fmt);
        }
        CloseClipboard();
    }
    Saved(items)
}

unsafe fn put(fmt: u32, bytes: &[u8]) {
    let h = GlobalAlloc(GMEM_MOVEABLE, bytes.len().max(1));
    if h.is_null() {
        return;
    }
    let p = GlobalLock(h) as *mut u8;
    std::ptr::copy_nonoverlapping(bytes.as_ptr(), p, bytes.len());
    GlobalUnlock(h);
    if SetClipboardData(fmt, h).is_null() {
        GlobalFree(h);
    }
}

/// Marca o conteúdo para ficar fora do histórico (Win+V) e da nuvem.
unsafe fn mark_private() {
    for name in ["ExcludeClipboardContentFromMonitorProcessing", "CanIncludeInClipboardHistory", "CanUploadToCloudClipboard"] {
        let f = RegisterClipboardFormatW(wide(name).as_ptr());
        if f != 0 {
            put(f, &0u32.to_le_bytes());
        }
    }
}

pub fn restore(saved: &Saved) {
    if !open_clipboard() {
        return;
    }
    unsafe {
        EmptyClipboard();
        for (fmt, bytes) in &saved.0 {
            put(*fmt, bytes);
        }
        mark_private();
        CloseClipboard();
    }
}

pub fn set_text(text: &str, private: bool) {
    if !open_clipboard() {
        return;
    }
    let crlf = text.replace("\r\n", "\n").replace('\n', "\r\n");
    let w = wide(&crlf);
    let bytes = unsafe { std::slice::from_raw_parts(w.as_ptr() as *const u8, w.len() * 2) };
    unsafe {
        EmptyClipboard();
        put(CF_UNICODETEXT, bytes);
        if private {
            mark_private();
        }
        CloseClipboard();
    }
}

fn get_text() -> Option<String> {
    if !open_clipboard() {
        return None;
    }
    unsafe {
        let h = GetClipboardData(CF_UNICODETEXT);
        let mut out = None;
        if !h.is_null() {
            let p = GlobalLock(h) as *const u16;
            if !p.is_null() {
                let max = GlobalSize(h) / 2;
                let len = (0..max).take_while(|&i| *p.add(i) != 0).count();
                out = Some(String::from_utf16_lossy(std::slice::from_raw_parts(p, len)));
                GlobalUnlock(h);
            }
        }
        CloseClipboard();
        out
    }
}

fn key(vk: u16, up: bool) -> INPUT {
    let mut i: INPUT = unsafe { std::mem::zeroed() };
    i.r#type = INPUT_KEYBOARD;
    i.Anonymous.ki = KEYBDINPUT {
        wVk: vk,
        wScan: 0,
        dwFlags: if up { KEYEVENTF_KEYUP } else { 0 },
        time: 0,
        dwExtraInfo: crate::hooks::INJECT_TAG,
    };
    i
}

/// Solta modificadores ainda pressionados (ex.: Alt do atalho) e envia Ctrl+<tecla>.
fn send_ctrl(letter: u16) {
    let mut inputs = Vec::new();
    for vk in [VK_MENU, VK_SHIFT, VK_LWIN, VK_RWIN, VK_CONTROL] {
        if unsafe { GetAsyncKeyState(vk as i32) } as u16 & 0x8000 != 0 {
            inputs.push(key(vk, true));
        }
    }
    inputs.extend([key(VK_CONTROL, false), key(letter, false), key(letter, true), key(VK_CONTROL, true)]);
    unsafe {
        SendInput(inputs.len() as u32, inputs.as_ptr(), std::mem::size_of::<INPUT>() as i32);
    }
}

/// Copia a seleção atual. Devolve None se nada foi copiado em 400 ms.
pub fn copy_selection() -> Option<String> {
    let before = unsafe { GetClipboardSequenceNumber() };
    send_ctrl(b'C' as u16);
    let deadline = Instant::now() + Duration::from_millis(400);
    while Instant::now() < deadline {
        if unsafe { GetClipboardSequenceNumber() } != before {
            std::thread::sleep(Duration::from_millis(15)); // deixa o app terminar de escrever
            return get_text().filter(|t| !t.trim().is_empty());
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    None
}

pub fn paste() {
    send_ctrl(b'V' as u16);
}

#[allow(dead_code)]
pub fn foreground() -> HWND {
    unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow() }
}
