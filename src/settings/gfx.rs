//! Desenho da janela de configurações: Direct2D para formas com antialiasing e DirectWrite
//! para texto com ClearType. Renderiza em software num bitmap e copia para a janela de uma
//! vez (sem piscar e sem criar dispositivo de GPU só para uma tela de ajustes).

use std::cell::RefCell;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::HDC;
use windows_numerics::Vector2;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::Graphics::Gdi as gdi;
use windows_sys::Win32::UI::WindowsAndMessaging::GetClientRect;

// ---------- geometria e cor ----------

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect { x, y, w, h }
    }
    pub fn r(&self) -> f32 {
        self.x + self.w
    }
    pub fn b(&self) -> f32 {
        self.y + self.h
    }
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.r() && y >= self.y && y < self.b()
    }
    pub fn inset(&self, dx: f32, dy: f32) -> Rect {
        Rect::new(self.x + dx, self.y + dy, (self.w - 2.0 * dx).max(0.0), (self.h - 2.0 * dy).max(0.0))
    }
    fn d2d(&self) -> D2D_RECT_F {
        D2D_RECT_F { left: self.x, top: self.y, right: self.r(), bottom: self.b() }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Color(pub f32, pub f32, pub f32, pub f32);

impl Color {
    pub const fn hex(v: u32) -> Color {
        Color(((v >> 16) & 0xff) as f32 / 255.0, ((v >> 8) & 0xff) as f32 / 255.0, (v & 0xff) as f32 / 255.0, 1.0)
    }
    pub const fn rgba(r: u8, g: u8, b: u8, a: f32) -> Color {
        Color(r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, a)
    }
    pub fn alpha(self, a: f32) -> Color {
        Color(self.0, self.1, self.2, self.3 * a)
    }
    /// Mistura linear (t = 0 → self, t = 1 → other).
    pub fn mix(self, other: Color, t: f32) -> Color {
        let l = |a: f32, b: f32| a + (b - a) * t;
        Color(l(self.0, other.0), l(self.1, other.1), l(self.2, other.2), l(self.3, other.3))
    }
    /// COLORREF (0x00BBGGRR) para controles GDI, sobre um fundo opaco.
    pub fn colorref(self, over: Color) -> u32 {
        let c = over.mix(Color(self.0, self.1, self.2, 1.0), self.3);
        let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
        b(c.0) | (b(c.1) << 8) | (b(c.2) << 16)
    }
    fn d2d(&self) -> D2D1_COLOR_F {
        D2D1_COLOR_F { r: self.0, g: self.1, b: self.2, a: self.3 }
    }
}

// ---------- fontes ----------

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Font {
    /// 12 px
    Small,
    /// 13 px
    Caption,
    /// 14 px
    Body,
    /// 14 px seminegrito
    Strong,
    /// 16 px seminegrito
    Title,
    /// 20 px seminegrito
    Heading,
    /// Ícones (Segoe Fluent Icons), 16 px
    Icon,
    /// Ícones, 12 px
    IconSmall,
}

const FONTS: [(Font, f32, i32, bool); 8] = [
    (Font::Small, 12.0, 400, false),
    (Font::Caption, 13.0, 400, false),
    (Font::Body, 14.0, 400, false),
    (Font::Strong, 14.0, 600, false),
    (Font::Title, 16.0, 600, false),
    (Font::Heading, 20.0, 600, false),
    (Font::Icon, 16.0, 400, true),
    (Font::IconSmall, 12.0, 400, true),
];

#[derive(Clone, Copy, PartialEq)]
pub enum Align {
    Left,
    Center,
    Right,
}

struct Shared {
    d2d: ID2D1Factory,
    dw: IDWriteFactory,
    formats: Vec<IDWriteTextFormat>,
}

thread_local! {
    static SHARED: RefCell<Option<Shared>> = const { RefCell::new(None) };
}

fn shared<R>(f: impl FnOnce(&Shared) -> R) -> R {
    SHARED.with_borrow_mut(|s| {
        if s.is_none() {
            *s = Some(create_shared().expect("Direct2D/DirectWrite"));
        }
        f(s.as_ref().unwrap())
    })
}

/// Solta as fábricas do Direct2D/DirectWrite (e os caches de fonte) ao fechar a janela.
pub fn release() {
    SHARED.with_borrow_mut(|s| *s = None);
}

fn create_shared() -> windows::core::Result<Shared> {
    unsafe {
        let d2d: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
        let dw: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
        let icons = icon_family(&dw);
        let mut formats = vec![];
        for (_, size, weight, icon) in FONTS {
            let family = if icon { icons } else { w!("Segoe UI Variable Text") };
            let family = if !icon && !has_family(&dw, family) { w!("Segoe UI") } else { family };
            let f = dw.CreateTextFormat(
                family,
                None,
                DWRITE_FONT_WEIGHT(weight),
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                w!("pt-BR"),
            )?;
            formats.push(f);
        }
        Ok(Shared { d2d, dw, formats })
    }
}

fn has_family(dw: &IDWriteFactory, name: PCWSTR) -> bool {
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

fn icon_family(dw: &IDWriteFactory) -> PCWSTR {
    if has_family(dw, w!("Segoe Fluent Icons")) { w!("Segoe Fluent Icons") } else { w!("Segoe MDL2 Assets") }
}

fn format(fx: &Shared, font: Font) -> &IDWriteTextFormat {
    let i = FONTS.iter().position(|f| f.0 == font).unwrap_or(2);
    &fx.formats[i]
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

/// Mede um texto (largura, altura) em DIPs. `max_w` = largura máxima para quebrar linhas.
pub fn measure(s: &str, font: Font, max_w: Option<f32>) -> (f32, f32) {
    shared(|fx| unsafe {
        let f = format(fx, font);
        let _ = f.SetWordWrapping(if max_w.is_some() { DWRITE_WORD_WRAPPING_WRAP } else { DWRITE_WORD_WRAPPING_NO_WRAP });
        let _ = f.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
        let Ok(layout) = fx.dw.CreateTextLayout(&wide(s), f, max_w.unwrap_or(10_000.0), 10_000.0) else {
            return (0.0, 0.0);
        };
        let mut m = DWRITE_TEXT_METRICS::default();
        let _ = layout.GetMetrics(&mut m);
        (m.widthIncludingTrailingWhitespace, m.height)
    })
}

// ---------- superfície de uma janela ----------

pub struct Surface {
    target: Option<ID2D1DCRenderTarget>,
    brush: Option<ID2D1SolidColorBrush>,
    memdc: gdi::HDC,
    bmp: gdi::HBITMAP,
    old: gdi::HGDIOBJ,
    size: (i32, i32),
}

impl Default for Surface {
    fn default() -> Self {
        Surface {
            target: None,
            brush: None,
            memdc: std::ptr::null_mut(),
            bmp: std::ptr::null_mut(),
            old: std::ptr::null_mut(),
            size: (0, 0),
        }
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        self.free_bitmap();
    }
}

impl Surface {
    fn free_bitmap(&mut self) {
        unsafe {
            if !self.memdc.is_null() {
                gdi::SelectObject(self.memdc, self.old);
                gdi::DeleteObject(self.bmp);
                gdi::DeleteDC(self.memdc);
            }
        }
        self.memdc = std::ptr::null_mut();
        self.size = (0, 0);
    }

    fn ensure(&mut self, hdc: gdi::HDC, w: i32, h: i32) -> bool {
        unsafe {
            if self.size != (w, h) || self.memdc.is_null() {
                self.free_bitmap();
                self.memdc = gdi::CreateCompatibleDC(hdc);
                self.bmp = gdi::CreateCompatibleBitmap(hdc, w.max(1), h.max(1));
                self.old = gdi::SelectObject(self.memdc, self.bmp);
                self.size = (w, h);
            }
            if self.target.is_none() {
                let props = D2D1_RENDER_TARGET_PROPERTIES {
                    r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                    pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_IGNORE },
                    dpiX: 0.0,
                    dpiY: 0.0,
                    usage: D2D1_RENDER_TARGET_USAGE_NONE,
                    minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
                };
                let Ok(t) = shared(|fx| fx.d2d.CreateDCRenderTarget(&props)) else { return false };
                let Ok(b) = t.CreateSolidColorBrush(&Color(0.0, 0.0, 0.0, 1.0).d2d(), None) else { return false };
                t.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_CLEARTYPE);
                self.target = Some(t);
                self.brush = Some(b);
            }
            true
        }
    }

    /// Verdadeiro quando o buffer ainda não existe ou o tamanho da janela mudou.
    pub fn needs_render(&self, hwnd: HWND) -> bool {
        unsafe {
            let mut rc = std::mem::zeroed();
            GetClientRect(hwnd, &mut rc);
            self.memdc.is_null() || self.size != (rc.right - rc.left, rc.bottom - rc.top)
        }
    }

    /// Renderiza a janela inteira no bitmap fora da tela. `draw` recebe um Canvas em DIPs (1 = 1/96 pol.).
    pub fn render(&mut self, hwnd: HWND, dpi: u32, draw: impl FnOnce(&Canvas)) -> bool {
        unsafe {
            let mut rc = std::mem::zeroed();
            GetClientRect(hwnd, &mut rc);
            let (w, h) = (rc.right - rc.left, rc.bottom - rc.top);
            if w <= 0 || h <= 0 {
                return true;
            }
            let hdc = gdi::GetDC(hwnd);
            let ok = !hdc.is_null() && self.ensure(hdc, w, h);
            if !hdc.is_null() {
                gdi::ReleaseDC(hwnd, hdc);
            }
            if !ok {
                return false;
            }
            let t = self.target.as_ref().unwrap();
            let bind = RECT { left: 0, top: 0, right: w, bottom: h };
            if t.BindDC(HDC(self.memdc as _), &bind).is_err() {
                return false;
            }
            t.SetDpi(dpi as f32, dpi as f32);
            t.BeginDraw();
            let canvas = Canvas { t, brush: self.brush.as_ref().unwrap() };
            draw(&canvas);
            if t.EndDraw(None, None).is_err() {
                self.target = None; // D2DERR_RECREATE_TARGET: recria no próximo quadro
                self.brush = None;
                return false;
            }
            true
        }
    }

    /// Copia a região inválida atual do bitmap fora da tela para a janela (WM_PAINT).
    pub fn blit(&self, hwnd: HWND) {
        unsafe {
            let mut ps: gdi::PAINTSTRUCT = std::mem::zeroed();
            let hdc = gdi::BeginPaint(hwnd, &mut ps);
            if !self.memdc.is_null() {
                let x = ps.rcPaint.left;
                let y = ps.rcPaint.top;
                let w = ps.rcPaint.right - x;
                let h = ps.rcPaint.bottom - y;
                if w > 0 && h > 0 {
                    gdi::BitBlt(hdc, x, y, w, h, self.memdc, x, y, gdi::SRCCOPY);
                }
            }
            gdi::EndPaint(hwnd, &ps);
        }
    }
}

// ---------- canvas ----------

pub struct Canvas<'a> {
    t: &'a ID2D1DCRenderTarget,
    brush: &'a ID2D1SolidColorBrush,
}

impl Canvas<'_> {
    fn brush(&self, c: Color) -> &ID2D1SolidColorBrush {
        unsafe { self.brush.SetColor(&c.d2d()) };
        self.brush
    }

    pub fn clear(&self, c: Color) {
        unsafe { self.t.Clear(Some(&c.d2d())) };
    }

    pub fn fill(&self, r: Rect, radius: f32, c: Color) {
        if c.3 <= 0.0 {
            return;
        }
        unsafe {
            if radius <= 0.0 {
                self.t.FillRectangle(&r.d2d(), self.brush(c));
            } else {
                let rr = D2D1_ROUNDED_RECT { rect: r.d2d(), radiusX: radius, radiusY: radius };
                self.t.FillRoundedRectangle(&rr, self.brush(c));
            }
        }
    }

    /// Contorno de 1 px nítido: o traço fica dentro do retângulo.
    pub fn stroke(&self, r: Rect, radius: f32, c: Color, width: f32) {
        if c.3 <= 0.0 {
            return;
        }
        let r = r.inset(width / 2.0, width / 2.0);
        unsafe {
            let rr = D2D1_ROUNDED_RECT { rect: r.d2d(), radiusX: radius, radiusY: radius };
            self.t.DrawRoundedRectangle(&rr, self.brush(c), width, None);
        }
    }

    pub fn hline(&self, x: f32, y: f32, w: f32, c: Color) {
        self.fill(Rect::new(x, y, w, 1.0), 0.0, c);
    }

    pub fn vline(&self, x: f32, y: f32, h: f32, c: Color) {
        self.fill(Rect::new(x, y, 1.0, h), 0.0, c);
    }


    pub fn circle(&self, cx: f32, cy: f32, radius: f32, c: Color) {
        unsafe {
            let e = D2D1_ELLIPSE { point: Vector2 { x: cx, y: cy }, radiusX: radius, radiusY: radius };
            self.t.FillEllipse(&e, self.brush(c));
        }
    }

    pub fn ring(&self, cx: f32, cy: f32, radius: f32, c: Color, width: f32) {
        unsafe {
            let e = D2D1_ELLIPSE { point: Vector2 { x: cx, y: cy }, radiusX: radius, radiusY: radius };
            self.t.DrawEllipse(&e, self.brush(c), width, None);
        }
    }

    /// Texto numa linha, centralizado na vertical dentro de `r`.
    pub fn text(&self, s: &str, r: Rect, font: Font, c: Color, align: Align) {
        self.draw_text(s, r, font, c, align, false);
    }

    /// Texto com quebra de linha, a partir do topo de `r`.
    pub fn paragraph(&self, s: &str, r: Rect, font: Font, c: Color) {
        self.draw_text(s, r, font, c, Align::Left, true);
    }

    fn draw_text(&self, s: &str, r: Rect, font: Font, c: Color, align: Align, wrap: bool) {
        if s.is_empty() {
            return;
        }
        shared(|fx| unsafe {
            let f = format(fx, font);
            let _ = f.SetTextAlignment(match align {
                Align::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
                Align::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
                Align::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
            });
            let _ = f.SetParagraphAlignment(if wrap { DWRITE_PARAGRAPH_ALIGNMENT_NEAR } else { DWRITE_PARAGRAPH_ALIGNMENT_CENTER });
            let _ = f.SetWordWrapping(if wrap { DWRITE_WORD_WRAPPING_WRAP } else { DWRITE_WORD_WRAPPING_NO_WRAP });
            self.t.DrawText(
                &wide(s),
                f,
                &r.d2d(),
                self.brush(c),
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        });
    }

    pub fn icon(&self, glyph: char, r: Rect, font: Font, c: Color) {
        self.text(&glyph.to_string(), r, font, c, Align::Center);
    }

}
