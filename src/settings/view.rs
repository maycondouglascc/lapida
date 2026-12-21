//! Layout e desenho da janela de configurações (estilo Ant Design, claro e escuro).
//! Tudo em DIPs; a janela converte para pixels.

use std::sync::OnceLock;
use std::time::Instant;

use super::data::{self, file_stem};
use super::gfx::{measure, Align, Canvas, Color, Font, Rect};
use super::{field, EngState, Id, Page, Sel, Tg, Tone, Ui, FOOTER, PAGES, SIDER};

const WHITE: Color = Color(1.0, 1.0, 1.0, 1.0);
const BRAND: Color = Color::hex(0x7c5cff);
const MAX_W: f32 = 720.0;

fn now_s() -> f32 {
    static T0: OnceLock<Instant> = OnceLock::new();
    T0.get_or_init(Instant::now).elapsed().as_secs_f32()
}

fn gb(mb: u64) -> String {
    format!("{:.1} GB", mb as f32 / 1024.0).replace('.', ",")
}

pub fn minutes_label(m: i64) -> String {
    match (m / 60, m % 60) {
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
    }
}

fn page_info(p: Page) -> (&'static str, &'static str, char) {
    match p {
        Page::General => ("Geral", "Como e quando a caixinha aparece.", '\u{E713}'),
        Page::Modes => (
            "Modos",
            "Os botões da caixinha, na ordem em que aparecem. Com o atalho, as teclas 1 a 9 escolhem o modo.",
            '\u{E70F}',
        ),
        Page::Model => ("Modelo", "O modelo roda no seu computador. Nenhum texto sai da máquina.", '\u{E950}'),
        Page::Advanced => ("Avançado", "Ajustes do motor local. Os padrões servem para quase todos os casos.", '\u{E90F}'),
    }
}

/// Modelos que podem ser escolhidos: (caminho, nome do arquivo sem extensão, MB).
pub fn model_choices(ui: &Ui) -> Vec<(String, String, u64)> {
    let mut v: Vec<(String, String, u64)> =
        ui.models.iter().filter(|m| !m.draft).map(|m| (m.path.clone(), m.name.clone(), m.size_mb)).collect();
    let cur = file_stem(&ui.draft.model);
    if !cur.is_empty() && !v.iter().any(|c| c.1.eq_ignore_ascii_case(&cur)) {
        v.push((ui.draft.model.clone(), cur, 0));
    }
    v
}

fn model_meta(stem: &str) -> (String, &'static str, bool) {
    let s = stem.to_ascii_lowercase();
    if s.contains("gemma-4-e2b") {
        ("Gemma 4 E2B".into(), "Melhor qualidade em PT e EN. Cerca de 2,6 s por texto.", true)
    } else if s.contains("qwen3.5-2b") {
        ("Qwen 3.5 2B".into(), "Mais leve, mas erra mais nas traduções.", false)
    } else if s.contains("qwen3.5-4b") {
        ("Qwen 3.5 4B".into(), "Boa qualidade, porém lento: cerca de 7,5 s por texto.", false)
    } else {
        (stem.to_string(), "Modelo GGUF adicionado por você.", false)
    }
}

pub fn edit_changed(ui: &mut Ui, idx: usize, text: String) {
    let d = &mut ui.draft;
    match idx {
        field::NAME => {
            if let Sel::Mode(i) = ui.sel {
                if let Some(m) = d.modes.get_mut(i) {
                    m.label = text;
                }
            }
        }
        field::INSTR => {
            if let Sel::Mode(i) = ui.sel {
                if let Some(m) = d.modes.get_mut(i) {
                    m.instruction = text;
                }
            }
        }
        field::BASE => d.base = text,
        field::TRY => ui.try_text = text,
        field::CTX => d.ctx = text,
        field::THREADS => d.threads = text,
        field::PORT => d.port = text,
        field::EXTRA => d.extra_args = text,
        field::SERVER => d.server = text,
        _ => {}
    }
    if ui.msg.as_ref().is_some_and(|m| m.1 == Tone::Error) {
        ui.msg = None;
    }
}

pub fn slider_drag(ui: &mut Ui, x: f32) {
    if let Some((_, r)) = ui.body_pane.hits.iter().find(|h| h.0 == Id::Slider) {
        let t = ((x - r.x) / r.w).clamp(0.0, 1.0);
        ui.draft.idle_minutes = 5 + ((t * 115.0) / 5.0).round() as i64 * 5;
    }
}

// ---------- contexto de desenho ----------

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Primary,
    Default,
    Ghost,
    Danger,
}

struct Cx<'a, 'b> {
    ui: &'a mut Ui,
    c: &'a Canvas<'b>,
    main: bool,
    placed: Vec<(usize, Rect)>,
}

impl Cx<'_, '_> {
    fn th(&self) -> super::Theme {
        self.ui.th
    }

    fn pane(&mut self) -> &mut super::Pane {
        if self.main { &mut self.ui.main_pane } else { &mut self.ui.body_pane }
    }

    fn hit(&mut self, id: Id, r: Rect) {
        self.pane().hits.push((id, r));
    }

    fn hovered(&mut self, id: Id) -> bool {
        self.pane().hover == id
    }

    fn pressed(&mut self, id: Id) -> bool {
        self.ui.pressed == id && self.hovered(id)
    }

    /// Animação de hover (0..1).
    fn hov(&mut self, id: Id, enabled: bool) -> f32 {
        let h = enabled && self.hovered(id);
        self.ui.anim((id, 1), if h { 1.0 } else { 0.0 })
    }

    fn text(&self, s: &str, r: Rect, f: Font, col: Color) {
        self.c.text(s, r, f, col, Align::Left);
    }

    fn card(&self, r: Rect) {
        let th = self.th();
        self.c.fill(r, 8.0, th.bg);
        self.c.stroke(r, 8.0, th.border2, 1.0);
    }

    fn section(&self, title: &str, x: f32, y: f32, w: f32) -> f32 {
        self.text(title, Rect::new(x + 2.0, y, w, 22.0), Font::Strong, self.th().text);
        y + 30.0
    }

    fn button_w(label: &str, icon: Option<char>) -> f32 {
        measure(label, Font::Body, None).0.ceil() + 30.0 + if icon.is_some() { 24.0 } else { 0.0 }
    }

    fn button(&mut self, id: Id, r: Rect, label: &str, icon: Option<char>, kind: Kind, enabled: bool) {
        let th = self.th();
        let h = self.hov(id, enabled);
        let down = enabled && self.pressed(id);
        let (bg, border, fg) = if !enabled {
            match kind {
                Kind::Ghost | Kind::Danger => (Color(0.0, 0.0, 0.0, 0.0), Color(0.0, 0.0, 0.0, 0.0), th.text_dis),
                _ => (th.fill2, th.border, th.text_dis),
            }
        } else {
            match kind {
                Kind::Primary => {
                    let bg = if down { th.primary_active } else { th.primary.mix(th.primary_hover, h) };
                    (bg, bg, WHITE)
                }
                Kind::Default => {
                    let accent = if down { th.primary_text_active } else { th.primary_text_hover };
                    (th.bg, th.border.mix(accent, h), th.text.mix(accent, h))
                }
                Kind::Ghost => (th.fill.alpha(h * if down { 1.6 } else { 1.0 }), Color(0.0, 0.0, 0.0, 0.0), th.text2.mix(th.text, h)),
                Kind::Danger => (th.error_bg.alpha(h), Color(0.0, 0.0, 0.0, 0.0), th.text2.mix(th.error, h)),
            }
        };
        self.c.fill(r, 6.0, bg);
        if border.3 > 0.0 && kind != Kind::Primary {
            self.c.stroke(r, 6.0, border, 1.0);
        }
        let tw = if label.is_empty() { 0.0 } else { measure(label, Font::Body, None).0.ceil() };
        let iw = if icon.is_some() { 16.0 } else { 0.0 };
        let gap = if icon.is_some() && !label.is_empty() { 8.0 } else { 0.0 };
        let mut x = r.x + (r.w - tw - iw - gap) / 2.0;
        if let Some(g) = icon {
            self.c.icon(g, Rect::new(x, r.y, 16.0, r.h), Font::Icon, fg);
            x += 16.0 + gap;
        }
        if !label.is_empty() {
            self.c.text(label, Rect::new(x, r.y, tw + 2.0, r.h), Font::Body, fg, Align::Left);
        }
        if enabled {
            self.hit(id, r);
        }
    }

    fn switch(&mut self, id: Id, x: f32, y: f32, on: bool, enabled: bool) {
        let th = self.th();
        let t = self.ui.anim((id, 0), if on { 1.0 } else { 0.0 });
        let h = self.hov(id, enabled);
        let off = th.switch_off.alpha(1.0 + 0.5 * h);
        let onc = th.primary.mix(th.primary_hover, h);
        let mut col = off.mix(onc, t);
        if !enabled {
            col = col.alpha(0.4);
        }
        self.c.fill(Rect::new(x, y, 44.0, 22.0), 11.0, col);
        let cx = x + 11.0 + t * 22.0;
        self.c.circle(cx, y + 11.0, 9.0, if enabled { WHITE } else { WHITE.alpha(0.8) });
        if enabled {
            self.hit(id, Rect::new(x - 4.0, y - 5.0, 52.0, 32.0));
        }
    }

    /// Moldura de campo de texto; o EDIT nativo é posicionado dentro dela.
    fn field(&mut self, idx: usize, r: Rect, readonly: bool) {
        let th = self.th();
        let id = Id::Field(idx as u8);
        let focus = self.ui.focus_edit == Some(idx);
        let h = self.hov(id, !readonly);
        let f = self.ui.anim((id, 0), if focus { 1.0 } else { 0.0 });
        if f > 0.0 {
            self.c.fill(Rect::new(r.x - 2.0, r.y - 2.0, r.w + 4.0, r.h + 4.0), 8.0, th.primary_text.alpha(0.14 * f));
        }
        self.c.fill(r, 6.0, th.bg);
        if readonly {
            self.c.fill(r, 6.0, th.fill3);
        }
        let border = th.border.mix(th.primary_text_hover, h).mix(th.primary_text, f);
        self.c.stroke(r, 6.0, border, 1.0);
        let inner = if field::multiline(idx) {
            Rect::new(r.x + 11.0, r.y + 6.0, r.w - 18.0, r.h - 12.0)
        } else {
            Rect::new(r.x + 11.0, r.y + (r.h - 20.0) / 2.0, r.w - 22.0, 20.0)
        };
        self.placed.push((idx, inner));
        self.hit(id, r);
    }

    fn label(&self, s: &str, x: f32, y: f32, w: f32) {
        self.text(s, Rect::new(x, y, w, 20.0), Font::Caption, self.th().text2);
    }
}

// ---------- linhas de ajuste ----------

enum Ctl {
    Switch(Tg, bool, bool),
    Hotkey,
    Device,
    Slider,
    Edit(usize, f32),
    Below(usize),
    Buttons(Vec<(Id, &'static str, char)>),
}

struct Row {
    title: &'static str,
    desc: String,
    ctl: Ctl,
}

fn row(title: &'static str, desc: impl Into<String>, ctl: Ctl) -> Row {
    Row { title, desc: desc.into(), ctl }
}

fn hotkey_caps(s: &str) -> Vec<String> {
    s.split('+')
        .map(|p| match p.trim() {
            "ctrl" => "Ctrl".to_string(),
            "alt" => "Alt".into(),
            "shift" => "Shift".into(),
            "win" => "Win".into(),
            "space" => "Espaço".into(),
            "enter" => "Enter".into(),
            k => k.to_ascii_uppercase(),
        })
        .collect()
}

const DEVICES: [&str; 2] = ["Placa de vídeo", "Só processador"];

fn seg_widths() -> [f32; 2] {
    DEVICES.map(|d| measure(d, Font::Body, None).0.ceil() + 28.0)
}

fn ctl_size(ctl: &Ctl) -> (f32, f32) {
    match ctl {
        Ctl::Switch(..) => (44.0, 22.0),
        Ctl::Hotkey => (236.0, 32.0),
        Ctl::Device => {
            let w = seg_widths();
            (w[0] + w[1] + 4.0, 32.0)
        }
        Ctl::Slider => (272.0, 32.0),
        Ctl::Edit(_, w) => (*w, 32.0),
        Ctl::Below(_) => (0.0, 0.0),
        Ctl::Buttons(b) => (b.iter().map(|(_, l, i)| Cx::button_w(l, Some(*i)) + 8.0).sum::<f32>() - 8.0, 32.0),
    }
}

impl Cx<'_, '_> {
    fn rows(&mut self, x: f32, y: f32, w: f32, rows: &[Row]) -> f32 {
        let th = self.th();
        let mut heights = vec![];
        for r in rows {
            let (cw, ch) = ctl_size(&r.ctl);
            let tw = w - 40.0 - if cw > 0.0 { cw + 24.0 } else { 0.0 };
            let dh = if r.desc.is_empty() { 0.0 } else { measure(&r.desc, Font::Caption, Some(tw)).1.ceil() };
            let mut text_h = 22.0 + if dh > 0.0 { 2.0 + dh } else { 0.0 };
            if matches!(r.ctl, Ctl::Below(_)) {
                text_h += 10.0 + 32.0;
            }
            heights.push((text_h.max(ch) + 32.0, tw, dh));
        }
        let total: f32 = heights.iter().map(|h| h.0).sum();
        self.card(Rect::new(x, y, w, total));
        let mut ry = y;
        for (i, (r, (rh, tw, dh))) in rows.iter().zip(heights).enumerate() {
            if i > 0 {
                self.c.hline(x + 20.0, ry, w - 40.0, th.border2);
            }
            let ty = ry + 16.0;
            self.text(r.title, Rect::new(x + 20.0, ty, tw, 22.0), Font::Body, th.text);
            if dh > 0.0 {
                self.c.paragraph(&r.desc, Rect::new(x + 20.0, ty + 24.0, tw, dh + 4.0), Font::Caption, th.text3);
            }
            let (cw, ch) = ctl_size(&r.ctl);
            let cx = x + w - 20.0 - cw;
            let cy = ry + (rh - ch) / 2.0;
            match &r.ctl {
                Ctl::Switch(t, on, en) => self.switch(Id::Toggle(*t), cx, cy, *on, *en),
                Ctl::Hotkey => self.hotkey(Rect::new(cx, cy, cw, ch)),
                Ctl::Device => self.device(cx, cy),
                Ctl::Slider => self.slider(Rect::new(cx, cy, cw, ch)),
                Ctl::Edit(f, _) => self.field(*f, Rect::new(cx, cy, cw, ch), false),
                Ctl::Below(f) => {
                    let fy = ty + 22.0 + if dh > 0.0 { 2.0 + dh } else { 0.0 } + 10.0;
                    self.field(*f, Rect::new(x + 20.0, fy, w - 40.0, 32.0), false);
                }
                Ctl::Buttons(b) => {
                    let mut bx = cx;
                    for (id, l, ic) in b {
                        let bw = Cx::button_w(l, Some(*ic));
                        self.button(*id, Rect::new(bx, cy, bw, 32.0), l, Some(*ic), Kind::Default, true);
                        bx += bw + 8.0;
                    }
                }
            }
            ry += rh;
        }
        total
    }

    fn hotkey(&mut self, r: Rect) {
        let th = self.th();
        let rec = self.ui.recording;
        let h = self.hov(Id::Hotkey, true);
        let f = self.ui.anim((Id::Hotkey, 0), if rec { 1.0 } else { 0.0 });
        if f > 0.0 {
            self.c.fill(Rect::new(r.x - 2.0, r.y - 2.0, r.w + 4.0, r.h + 4.0), 8.0, th.primary_text.alpha(0.14 * f));
        }
        self.c.fill(r, 6.0, th.bg);
        self.c.stroke(r, 6.0, th.border.mix(th.primary_text_hover, h).mix(th.primary_text, f), 1.0);
        if rec {
            self.text("Pressione as teclas…", Rect::new(r.x + 12.0, r.y, r.w - 60.0, r.h), Font::Body, th.primary_text);
            self.c.text("Esc", Rect::new(r.r() - 44.0, r.y, 32.0, r.h), Font::Caption, th.text3, Align::Right);
        } else {
            let mut x = r.x + 8.0;
            for cap in hotkey_caps(&self.ui.draft.hotkey) {
                let w = measure(&cap, Font::Caption, None).0.ceil() + 14.0;
                let kr = Rect::new(x, r.y + 5.0, w, 22.0);
                self.c.fill(kr, 4.0, th.fill2);
                self.c.stroke(kr, 4.0, th.border, 1.0);
                self.c.text(&cap, kr, Font::Caption, th.text, Align::Center);
                x += w + 4.0;
            }
            self.c.icon('\u{E70F}', Rect::new(r.r() - 30.0, r.y, 20.0, r.h), Font::IconSmall, th.text3.mix(th.primary_text_hover, h));
        }
        self.hit(Id::Hotkey, r);
    }

    fn device(&mut self, x: f32, y: f32) {
        let th = self.th();
        let w = seg_widths();
        let sel = if self.ui.draft.gpu_layers > 0 { 0 } else { 1 };
        let total = Rect::new(x, y, w[0] + w[1] + 4.0, 32.0);
        self.c.fill(total, 6.0, th.fill2);
        let t = self.ui.anim((Id::Device(9), 0), sel as f32);
        let tx = x + 2.0 + t * w[0];
        let tw = w[0] + (w[1] - w[0]) * t;
        let thumb = Rect::new(tx, y + 2.0, tw, 28.0);
        self.c.fill(thumb, 4.0, if self.ui.dark { Color::hex(0x3a3a3a) } else { th.bg });
        if !self.ui.dark {
            self.c.stroke(thumb, 4.0, th.border2, 1.0);
        }
        let mut ox = x + 2.0;
        for (i, label) in DEVICES.iter().enumerate() {
            let id = Id::Device(i as u8);
            let h = self.hov(id, i != sel);
            let col = if i == sel { th.text } else { th.text2.mix(th.text, h) };
            let r = Rect::new(ox, y + 2.0, w[i], 28.0);
            self.c.text(label, r, Font::Body, col, Align::Center);
            if i != sel {
                self.hit(id, r);
            }
            ox += w[i];
        }
    }

    fn slider(&mut self, r: Rect) {
        let th = self.th();
        let v = self.ui.draft.idle_minutes.clamp(5, 120);
        let label = minutes_label(self.ui.draft.idle_minutes);
        let track = Rect::new(r.x + 6.0, r.y + r.h / 2.0 - 2.0, r.w - 92.0, 4.0);
        let t = (v - 5) as f32 / 115.0;
        let h = self.hov(Id::Slider, true).max(if self.ui.dragging { 1.0 } else { 0.0 });
        self.c.fill(track, 2.0, th.fill);
        self.c.fill(Rect::new(track.x, track.y, track.w * t, 4.0), 2.0, th.primary_border.mix(th.primary, h));
        let hx = track.x + track.w * t;
        let cy = track.y + 2.0;
        self.c.circle(hx, cy, 7.0 + h, th.bg);
        self.c.ring(hx, cy, 6.0 + h, th.primary_border.mix(th.primary, h), 2.0);
        self.text(&label, Rect::new(track.r() + 16.0, r.y, 76.0, r.h), Font::Body, th.text);
        self.hit(Id::Slider, Rect::new(track.x, r.y, track.w, r.h));
    }
}

// ---------- janela principal: barra lateral e rodapé ----------

pub fn paint_main(ui: &mut Ui, c: &Canvas) {
    let (w, h) = unsafe {
        let mut rc = std::mem::zeroed();
        windows_sys::Win32::UI::WindowsAndMessaging::GetClientRect(ui.main, &mut rc);
        (ui.dip(rc.right), ui.dip(rc.bottom))
    };
    let th = ui.th;
    ui.main_pane.hits.clear();
    c.clear(th.layout);
    let mut cx = Cx { ui, c, main: true, placed: vec![] };

    // Barra lateral
    c.fill(Rect::new(0.0, 0.0, SIDER, h), 0.0, th.bg);
    c.vline(SIDER - 1.0, 0.0, h, th.border2);
    let logo = Rect::new(20.0, 22.0, 32.0, 32.0);
    c.fill(logo, 8.0, BRAND);
    for (i, len) in [17.0, 14.0, 10.0].iter().enumerate() {
        c.fill(Rect::new(logo.x + 8.0, logo.y + 9.0 + i as f32 * 6.0, *len, 3.0), 1.5, WHITE);
    }
    cx.text("Lapida", Rect::new(64.0, 20.0, 140.0, 20.0), Font::Title, th.text);
    cx.text("Configurações", Rect::new(64.0, 39.0, 140.0, 18.0), Font::Small, th.text3);

    let mut y = 84.0;
    for (i, p) in PAGES.iter().enumerate() {
        let id = Id::Nav(i as u8);
        let sel = cx.ui.page == *p;
        let hv = cx.hov(id, !sel);
        let s = cx.ui.anim((id, 0), if sel { 1.0 } else { 0.0 });
        let r = Rect::new(8.0, y, SIDER - 16.0, 40.0);
        c.fill(r, 8.0, th.fill2.alpha(hv * (1.0 - s)));
        c.fill(r, 8.0, th.primary_bg.alpha(s));
        let (name, _, glyph) = page_info(*p);
        let col = th.text.mix(th.primary_text, s);
        c.icon(glyph, Rect::new(r.x + 14.0, r.y, 18.0, r.h), Font::Icon, col);
        cx.text(name, Rect::new(r.x + 44.0, r.y, r.w - 52.0, r.h), if sel { Font::Strong } else { Font::Body }, col);
        if !sel {
            cx.hit(id, r);
        }
        y += 44.0;
    }

    // Estado do motor
    let footer_top = h - FOOTER;
    if let Some(st) = cx.ui.status {
        let (label, dot) = match st.engine {
            EngState::Ready => ("Modelo pronto", th.success),
            EngState::Loading => ("Carregando modelo…", th.primary_text),
            EngState::Sleeping => ("Modelo em repouso", th.text3),
            EngState::Missing => ("Motor não encontrado", th.error),
        };
        let detail = match st.engine {
            EngState::Ready | EngState::Loading => format!("Usando {} · App {} MB", gb(st.engine_mb), st.app_mb),
            EngState::Sleeping => format!("Sem uso de memória · App {} MB", st.app_mb),
            EngState::Missing => "Confira o caminho em Avançado.".to_string(),
        };
        let action = match st.engine {
            EngState::Ready => Some(("Liberar memória", '\u{E7E8}')),
            EngState::Sleeping => Some(("Carregar agora", '\u{E768}')),
            _ => None,
        };
        let ch = 16.0 + 20.0 + 18.0 + if action.is_some() { 40.0 } else { 0.0 } + 14.0;
        let r = Rect::new(12.0, footer_top.max(y + 16.0) + FOOTER - 16.0 - ch, SIDER - 24.0, ch);
        c.fill(r, 8.0, th.fill3);
        c.stroke(r, 8.0, th.border2, 1.0);
        let pulse = if st.engine == EngState::Loading { 0.55 + 0.45 * (now_s() * 4.0).sin() } else { 1.0 };
        c.circle(r.x + 18.0, r.y + 26.0, 4.0, dot.alpha(pulse));
        cx.text(label, Rect::new(r.x + 30.0, r.y + 16.0, r.w - 38.0, 20.0), Font::Strong, th.text);
        cx.text(&detail, Rect::new(r.x + 14.0, r.y + 36.0, r.w - 20.0, 18.0), Font::Small, th.text3);
        if let Some((l, ic)) = action {
            let bw = r.w - 28.0;
            let busy = cx.ui.engine_busy;
            cx.button(Id::Engine, Rect::new(r.x + 14.0, r.y + 62.0, bw, 30.0), l, Some(ic), Kind::Default, !busy);
        }
    }

    // Rodapé
    let fr = Rect::new(SIDER, footer_top, w - SIDER, FOOTER);
    c.fill(fr, 0.0, th.bg);
    c.hline(SIDER, footer_top, w - SIDER, th.border2);
    let dirty = cx.ui.dirty();
    let save_w = Cx::button_w("Salvar", None) + 8.0;
    let disc_w = Cx::button_w("Descartar", None);
    let by = footer_top + (FOOTER - 32.0) / 2.0;
    let sx = w - 24.0 - save_w;
    cx.button(Id::Save, Rect::new(sx, by, save_w, 32.0), "Salvar", None, Kind::Primary, dirty);
    cx.button(Id::Discard, Rect::new(sx - 8.0 - disc_w, by, disc_w, 32.0), "Descartar", None, Kind::Default, dirty);
    let msg_r = Rect::new(SIDER + 24.0, footer_top, sx - 8.0 - disc_w - SIDER - 40.0, FOOTER);
    if let Some((text, tone, _)) = cx.ui.msg.clone() {
        let (glyph, col) = match tone {
            Tone::Success => ('\u{E73E}', th.success),
            Tone::Info => ('\u{E946}', th.primary_text),
            Tone::Warning => ('\u{E7BA}', th.warning),
            Tone::Error => ('\u{EA39}', th.error),
        };
        c.icon(glyph, Rect::new(msg_r.x, msg_r.y, 16.0, msg_r.h), Font::Icon, col);
        let tr = Rect::new(msg_r.x + 26.0, msg_r.y, msg_r.w - 26.0, msg_r.h);
        let lines = measure(&text, Font::Caption, Some(tr.w)).1;
        if lines > 20.0 {
            c.paragraph(&text, Rect::new(tr.x, tr.y + (tr.h - lines) / 2.0, tr.w, lines + 4.0), Font::Caption, th.text);
        } else {
            cx.text(&text, tr, Font::Body, th.text);
        }
    } else if dirty {
        c.circle(msg_r.x + 4.0, msg_r.y + msg_r.h / 2.0, 4.0, th.warning);
        cx.text("Você tem alterações não salvas.", Rect::new(msg_r.x + 16.0, msg_r.y, msg_r.w - 16.0, msg_r.h), Font::Body, th.text2);
    } else {
        cx.text("Ctrl+S salva · Esc fecha", msg_r, Font::Caption, th.text3);
    }
}

// ---------- página ----------

pub fn paint_body(ui: &mut Ui, c: &Canvas) -> Vec<(usize, Rect)> {
    let (bw, bh) = unsafe {
        let mut rc = std::mem::zeroed();
        windows_sys::Win32::UI::WindowsAndMessaging::GetClientRect(ui.body, &mut rc);
        (ui.dip(rc.right), ui.dip(rc.bottom))
    };
    let th = ui.th;
    ui.body_pane.hits.clear();
    c.clear(th.layout);
    let target = ui.scroll;
    let k = 1.0 - (-ui.dt / 0.05).exp();
    let sv = ui.anims.entry((Id::Scroll, 0)).or_insert(target);
    *sv += (target - *sv) * k;
    if (target - *sv).abs() < 0.5 {
        *sv = target;
    } else {
        ui.anim_flag = true;
    }
    let scale = ui.dpi as f32 / 96.0;
    let scroll = (*sv * scale).round() / scale;

    let w = (bw - 64.0).min(MAX_W);
    let x = ((bw - w) / 2.0).max(32.0);
    let mut y = 28.0 - scroll;
    let page = ui.page;
    let mut cx = Cx { ui, c, main: false, placed: vec![] };

    let (title, desc, _) = page_info(page);
    cx.text(title, Rect::new(x, y, w, 30.0), Font::Heading, th.text);
    y += 34.0;
    let dh = measure(desc, Font::Body, Some(w)).1;
    c.paragraph(desc, Rect::new(x, y, w, dh + 4.0), Font::Body, th.text2);
    y += dh + 24.0;

    y = match page {
        Page::General => general(&mut cx, x, y, w),
        Page::Modes => modes(&mut cx, x, y, w),
        Page::Model => model(&mut cx, x, y, w),
        Page::Advanced => advanced(&mut cx, x, y, w),
    };

    let content_h = y + scroll + 32.0;
    let placed = std::mem::take(&mut cx.placed);
    let ui = cx.ui;
    ui.content_h = content_h;
    let max = (content_h - bh).max(0.0);
    if ui.scroll > max {
        ui.scroll = max;
        ui.anim_flag = true;
    }
    // Barra de rolagem fina (só indica a posição).
    if max > 0.0 {
        let th_h = (bh * bh / content_h).max(32.0);
        let ty = (scroll / max).clamp(0.0, 1.0) * (bh - th_h - 8.0) + 4.0;
        c.fill(Rect::new(bw - 8.0, ty, 4.0, th_h), 2.0, th.text3.alpha(0.5));
    }
    placed
}

fn general(cx: &mut Cx, x: f32, mut y: f32, w: f32) -> f32 {
    let d = cx.ui.draft.clone();
    y = cx.section("Caixinha", x, y, w);
    y += cx.rows(
        x,
        y,
        w,
        &[
            row(
                "Abrir ao selecionar com o mouse",
                "A caixinha aparece quando você arrasta sobre um texto ou dá duplo clique numa palavra.",
                Ctl::Switch(Tg::AutoPopup, d.auto_popup, true),
            ),
            row(
                "Atalho de teclado",
                "Abre a caixinha para o texto já selecionado pelo teclado. Clique na caixa para trocar.",
                Ctl::Hotkey,
            ),
        ],
    );
    y += 28.0;
    y = cx.section("Sistema", x, y, w);
    y += cx.rows(
        x,
        y,
        w,
        &[row(
            "Iniciar com o Windows",
            "O Lapida fica na bandeja, pronto para usar, sem ocupar a barra de tarefas.",
            Ctl::Switch(Tg::Autostart, d.autostart, true),
        )],
    );
    y += 20.0;
    let th = cx.th();
    cx.c.icon('\u{E946}', Rect::new(x + 2.0, y, 16.0, 20.0), Font::IconSmall, th.text3);
    cx.text("Depois de formatar, Ctrl+Z desfaz a troca.", Rect::new(x + 24.0, y, w - 24.0, 20.0), Font::Caption, th.text3);
    y + 20.0
}

fn modes(cx: &mut Cx, x: f32, mut y: f32, w: f32) -> f32 {
    let th = cx.th();
    let n = cx.ui.draft.modes.len();
    let sel = cx.ui.sel;
    const LIST_W: f32 = 212.0;

    // Altura do editor
    let ex = x + LIST_W + 24.0;
    let ew = x + w - 24.0 - ex;
    let hint = "Diga o que fazer com o texto. Na tradução, {target} vira o idioma de destino.";
    let base_desc = "Valem para todos os modos. Cada modo soma a própria instrução a estas regras.";
    let editor_h = match sel {
        Sel::Mode(_) => 20.0 + 32.0 + 16.0 + 24.0 + 32.0 + 16.0 + 24.0 + 168.0 + 8.0 + measure(hint, Font::Caption, Some(ew)).1 + 24.0,
        Sel::Base => 20.0 + 32.0 + 4.0 + measure(base_desc, Font::Caption, Some(ew)).1 + 16.0 + 280.0 + 24.0,
    };
    let list_h = 8.0 + (n as f32) * 38.0 + if n < 9 { 38.0 } else { 0.0 } + 17.0 + 38.0 + 8.0 + 36.0 + 8.0;
    let card = Rect::new(x, y, w, editor_h.max(list_h));
    cx.card(card);
    cx.c.vline(x + LIST_W, y + 1.0, card.h - 2.0, th.border2);

    // Lista
    let mut ly = y + 8.0;
    let item = |cx: &mut Cx, id: Id, ly: f32, selected: bool, lead: &str, lead_icon: Option<char>, text: &str, accent: bool| {
        let r = Rect::new(x + 8.0, ly, LIST_W - 16.0, 36.0);
        let h = cx.hov(id, !selected);
        let s = cx.ui.anim((id, 0), if selected { 1.0 } else { 0.0 });
        cx.c.fill(r, 6.0, th.fill2.alpha(h * (1.0 - s)));
        cx.c.fill(r, 6.0, th.primary_bg.alpha(s));
        let col = if accent { th.primary_text } else { th.text.mix(th.primary_text, s) };
        match lead_icon {
            Some(g) => cx.c.icon(g, Rect::new(r.x + 8.0, r.y, 20.0, r.h), Font::IconSmall, if accent { th.primary_text } else { th.text3.mix(th.primary_text, s) }),
            None => cx.c.text(lead, Rect::new(r.x + 8.0, r.y, 20.0, r.h), Font::Caption, th.text3.mix(th.primary_text, s), Align::Center),
        }
        cx.text(text, Rect::new(r.x + 36.0, r.y, r.w - 44.0, r.h), if selected { Font::Strong } else { Font::Body }, col);
        if !selected {
            cx.hit(id, r);
        }
    };
    for i in 0..n {
        let label = cx.ui.draft.modes[i].label.clone();
        let label = if label.trim().is_empty() { "Sem nome".to_string() } else { label };
        item(cx, Id::ModeItem(i as u8), ly, sel == Sel::Mode(i), &(i + 1).to_string(), None, &label, false);
        ly += 38.0;
    }
    if n < 9 {
        item(cx, Id::AddMode, ly, false, "", Some('\u{E710}'), "Adicionar modo", true);
        ly += 38.0;
    }
    cx.c.hline(x + 16.0, ly + 8.0, LIST_W - 32.0, th.border2);
    ly += 17.0;
    item(cx, Id::BaseItem, ly, sel == Sel::Base, "", Some('\u{E8A5}'), "Regras gerais", false);
    ly += 46.0;
    let rw = Cx::button_w("Restaurar padrão", Some('\u{E777}')) - 12.0;
    cx.button(Id::Restore, Rect::new(x + 8.0, ly, rw, 32.0), "Restaurar padrão", Some('\u{E777}'), Kind::Ghost, true);

    // Editor
    let mut ey = y + 20.0;
    match sel {
        Sel::Mode(i) => {
            cx.text(&format!("Modo {}", i + 1), Rect::new(ex, ey, ew - 120.0, 32.0), Font::Title, th.text);
            let bx = ex + ew - 3.0 * 32.0 - 8.0;
            cx.button(Id::Up, Rect::new(bx, ey, 32.0, 32.0), "", Some('\u{E70E}'), Kind::Ghost, i > 0);
            cx.button(Id::Down, Rect::new(bx + 36.0, ey, 32.0, 32.0), "", Some('\u{E70D}'), Kind::Ghost, i + 1 < n);
            cx.button(Id::Remove, Rect::new(bx + 72.0, ey, 32.0, 32.0), "", Some('\u{E74D}'), Kind::Danger, n > 1);
            ey += 32.0 + 16.0;
            cx.label("Nome no botão", ex, ey, ew);
            ey += 24.0;
            cx.field(field::NAME, Rect::new(ex, ey, ew.min(280.0), 32.0), false);
            ey += 32.0 + 16.0;
            cx.label("Instrução", ex, ey, ew);
            ey += 24.0;
            cx.field(field::INSTR, Rect::new(ex, ey, ew, 168.0), false);
            ey += 168.0 + 8.0;
            let hh = measure(hint, Font::Caption, Some(ew)).1;
            cx.c.paragraph(hint, Rect::new(ex, ey, ew, hh + 4.0), Font::Caption, th.text3);
        }
        Sel::Base => {
            cx.text("Regras gerais", Rect::new(ex, ey, ew, 32.0), Font::Title, th.text);
            ey += 36.0;
            let dh = measure(base_desc, Font::Caption, Some(ew)).1;
            cx.c.paragraph(base_desc, Rect::new(ex, ey, ew, dh + 4.0), Font::Caption, th.text3);
            ey += dh + 16.0;
            cx.field(field::BASE, Rect::new(ex, ey, ew, 280.0), false);
        }
    }
    y += card.h;

    // Experimentar
    let Sel::Mode(i) = sel else { return y };
    y += 28.0;
    y = cx.section("Experimentar", x, y, w);
    let has_out = matches!(cx.ui.try_out, Some(Ok(_)));
    let ch = 20.0 + 24.0 + 96.0 + 16.0 + 32.0 + if has_out { 16.0 + 24.0 + 132.0 } else { 0.0 } + 20.0;
    cx.card(Rect::new(x, y, w, ch));
    let (ix, iw) = (x + 20.0, w - 40.0);
    let mut ty = y + 20.0;
    cx.label("Texto de exemplo", ix, ty, iw);
    ty += 24.0;
    cx.field(field::TRY, Rect::new(ix, ty, iw, 96.0), false);
    ty += 96.0 + 16.0;
    let label = cx.ui.draft.modes.get(i).map(|m| m.label.trim().to_string()).unwrap_or_default();
    let trying = cx.ui.trying;
    let blabel = if trying { "Formatando…".to_string() } else { format!("Testar “{label}”") };
    let bw = Cx::button_w(&blabel, Some('\u{E768}'));
    cx.button(Id::Try, Rect::new(ix, ty, bw, 32.0), &blabel, Some('\u{E768}'), Kind::Primary, !trying);
    if trying {
        let t = now_s();
        for k in 0..3 {
            let a = 0.3 + 0.7 * (((t * 5.0) - k as f32 * 0.7).sin() * 0.5 + 0.5);
            cx.c.circle(ix + bw + 20.0 + k as f32 * 10.0, ty + 16.0, 3.0, th.primary_text.alpha(a));
        }
    } else if let Some(Ok((_, ms))) = &cx.ui.try_out {
        let s = format!("Pronto em {:.1} s", *ms as f32 / 1000.0).replace('.', ",");
        cx.text(&s, Rect::new(ix + bw + 16.0, ty, 200.0, 32.0), Font::Caption, th.text3);
    }
    ty += 32.0;
    if has_out {
        ty += 16.0;
        cx.label("Resultado", ix, ty, iw);
        ty += 24.0;
        cx.field(field::OUT, Rect::new(ix, ty, iw, 132.0), true);
    }
    y + ch
}

fn model(cx: &mut Cx, x: f32, mut y: f32, w: f32) -> f32 {
    let th = cx.th();
    let choices = model_choices(cx.ui);
    let cur = file_stem(&cx.ui.draft.model);
    y = cx.section("Modelo", x, y, w);
    if choices.is_empty() {
        let r = Rect::new(x, y, w, 72.0);
        cx.card(r);
        cx.c.paragraph(
            "Nenhum modelo em runtime\\models. Coloque um arquivo .gguf lá e reabra esta janela.",
            r.inset(20.0, 16.0),
            Font::Body,
            th.text2,
        );
        y += 72.0;
    }
    for (i, (_, stem, mb)) in choices.iter().enumerate() {
        let id = Id::Model(i as u16);
        let sel = stem.eq_ignore_ascii_case(&cur);
        let (name, note, rec) = model_meta(stem);
        let note = if *mb == 0 { "Arquivo não encontrado em runtime\\models." } else { note };
        let r = Rect::new(x, y, w, 68.0);
        let h = cx.hov(id, !sel);
        let s = cx.ui.anim((id, 0), if sel { 1.0 } else { 0.0 });
        cx.c.fill(r, 8.0, th.bg);
        cx.c.fill(r, 8.0, th.primary_bg.alpha(s * 0.6));
        cx.c.stroke(r, 8.0, th.border2.mix(th.primary_text_hover, h).mix(th.primary_text, s), 1.0);
        // rádio
        let (rx, ry) = (r.x + 28.0, r.y + r.h / 2.0);
        cx.c.circle(rx, ry, 8.0, th.bg);
        cx.c.ring(rx, ry, 7.5, th.border.mix(th.primary_text, s.max(h)), 1.0);
        if s > 0.0 {
            cx.c.circle(rx, ry, 8.0 * s, th.primary);
            cx.c.circle(rx, ry, 3.5 * s, WHITE);
        }
        let tx = r.x + 52.0;
        let nw = measure(&name, Font::Strong, None).0.ceil();
        cx.text(&name, Rect::new(tx, r.y + 14.0, nw + 2.0, 22.0), Font::Strong, th.text);
        if rec {
            let tw = measure("Recomendado", Font::Small, None).0.ceil() + 14.0;
            let tr = Rect::new(tx + nw + 8.0, r.y + 15.0, tw, 20.0);
            cx.c.fill(tr, 4.0, th.primary_bg);
            cx.c.stroke(tr, 4.0, th.primary_border, 1.0);
            cx.c.text("Recomendado", tr, Font::Small, th.primary_text, Align::Center);
        }
        cx.text(note, Rect::new(tx, r.y + 36.0, r.w - 52.0 - 100.0, 18.0), Font::Caption, th.text3);
        if *mb > 0 {
            cx.c.text(&gb(*mb), Rect::new(r.r() - 120.0, r.y, 100.0, r.h), Font::Caption, th.text3, Align::Right);
        }
        if !sel {
            cx.hit(id, r);
        }
        y += 68.0 + 8.0;
    }
    y += 20.0;
    let d = cx.ui.draft.clone();
    let mtp = data::draft_for(&cx.ui.models, &d.model).is_some();
    let device_desc = if d.gpu_layers > 0 {
        "Mais rápido. Usa a placa de vídeo integrada."
    } else {
        "Mais lento, mas deixa a placa de vídeo livre."
    };
    y = cx.section("Desempenho", x, y, w);
    y += cx.rows(
        x,
        y,
        w,
        &[
            row("Onde rodar", device_desc, Ctl::Device),
            row(
                "Geração acelerada (MTP)",
                if mtp {
                    "Um rascunho pequeno adianta as palavras. Cerca de 20% mais rápido na placa de vídeo."
                } else {
                    "Indisponível: não há arquivo mtp-<modelo>.gguf para este modelo."
                },
                Ctl::Switch(Tg::Mtp, mtp && !d.draft_model.is_empty(), mtp),
            ),
            row(
                "Carregar ao abrir o app",
                "O primeiro uso não espera o modelo carregar.",
                Ctl::Switch(Tg::Preload, d.preload, true),
            ),
            row("Liberar memória após", "Tempo sem uso até descarregar o modelo da memória.", Ctl::Slider),
        ],
    );
    y
}

fn advanced(cx: &mut Cx, x: f32, mut y: f32, w: f32) -> f32 {
    let log = cx.ui.draft.log;
    y = cx.section("Motor", x, y, w);
    y += cx.rows(
        x,
        y,
        w,
        &[
            row("Contexto", "Tamanho máximo de texto mais resposta, em tokens. 4096 basta para mensagens.", Ctl::Edit(field::CTX, 120.0)),
            row("Threads", "Núcleos de processador usados. 0 escolhe sozinho.", Ctl::Edit(field::THREADS, 120.0)),
            row("Porta", "Porta local do motor. Mude só se outro programa usar a mesma.", Ctl::Edit(field::PORT, 120.0)),
            row("Argumentos extras", "Repassados ao llama-server como estão.", Ctl::Below(field::EXTRA)),
            row("Servidor", "Caminho do llama-server.exe. Caminhos relativos partem da pasta do app.", Ctl::Below(field::SERVER)),
        ],
    );
    y += 28.0;
    y = cx.section("Diagnóstico", x, y, w);
    y += cx.rows(
        x,
        y,
        w,
        &[
            row("Registrar tempos", "Grava cada etapa em lapida.log, para investigar lentidão.", Ctl::Switch(Tg::Log, log, true)),
            row(
                "Arquivos",
                "O log e a pasta com o lapida.ini, o motor e os modelos.",
                Ctl::Buttons(vec![(Id::OpenLog, "Abrir log", '\u{E8A5}'), (Id::OpenFolder, "Abrir pasta", '\u{E838}')]),
            ),
        ],
    );
    y
}
