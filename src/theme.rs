//! Token di design (tema chiaro e scuro), caratteri e stile dei widget.

use std::sync::Arc;

use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, RichText, Stroke, TextStyle,
    Visuals, vec2,
};

fn hex(s: &str) -> Color32 {
    Color32::from_hex(s).unwrap_or(Color32::MAGENTA)
}

#[derive(Clone)]
pub struct Pal {
    pub dark: bool,
    pub ground: Color32,
    pub surface: Color32,
    pub soft: Color32,
    pub nav: Color32,
    pub ink: Color32,
    pub ink2: Color32,
    pub text2: Color32,
    pub muted: Color32,
    pub line: Color32,
    pub line2: Color32,
    pub rule: Color32,
    pub axis: Color32,
    pub crit: Color32,
    pub crit_dark: Color32,
    pub primary: Color32,
    pub on_primary: Color32,
    pub selbg: Color32,
    /// carico rispetto alla soglia: <40%, <55%, <75%, <90%, <100%, oltre
    pub levels: [Color32; 6],
    pub heat: [Color32; 4],
    pub servers: [Color32; 8],
    /// (sfondo, testo) per Alta, Media, Bassa
    pub sev: [(Color32, Color32); 3],
}

impl Pal {
    pub fn new(dark: bool) -> Self {
        let p = |l: &str, d: &str| hex(if dark { d } else { l });
        let arr6 = |l: [&str; 6], d: [&str; 6]| {
            let src = if dark { d } else { l };
            [hex(src[0]), hex(src[1]), hex(src[2]), hex(src[3]), hex(src[4]), hex(src[5])]
        };
        let servers_l = ["#1F6F78", "#4A4FA3", "#A0701E", "#8E3B6E", "#2F6B3A", "#3E5C76", "#7A2E3B", "#6B4E2E"];
        let servers_d = ["#4FB3BD", "#9A9EF0", "#D9A548", "#D683B6", "#6DC07C", "#8FB3D6", "#E0899A", "#C49A6C"];
        let sv = if dark { servers_d } else { servers_l };
        Pal {
            dark,
            ground: p("#EDF0F2", "#161B21"),
            surface: p("#FFFFFF", "#1F262E"),
            soft: p("#F4F6F8", "#262E37"),
            nav: p("#DCE2E7", "#262E37"),
            ink: p("#1E2A36", "#E6EBF0"),
            ink2: p("#2E3B47", "#CBD3DA"),
            text2: p("#3D4A56", "#AEB8C2"),
            muted: p("#5B6874", "#94A1AD"),
            line: p("#D5DCE2", "#2E3742"),
            line2: p("#C3CDD5", "#3C4753"),
            rule: p("#EEF1F3", "#283039"),
            axis: p("#9AA7B2", "#4A5663"),
            crit: p("#B5482A", "#E07A55"),
            crit_dark: p("#7A1E12", "#F4A58C"),
            primary: p("#1E2A36", "#E6EBF0"),
            on_primary: p("#FFFFFF", "#161B21"),
            selbg: p("#DCE6EE", "#2D3D4D"),
            levels: arr6(
                ["#E3E8EC", "#C3CFD8", "#9DB0BF", "#D9913F", "#B5482A", "#7A1E12"],
                ["#2A333D", "#3A4E61", "#55728B", "#B9802F", "#D9643C", "#F59877"],
            ),
            heat: if dark {
                [hex("#262E37"), hex("#7A4A30"), hex("#B5603A"), hex("#F0906C")]
            } else {
                [hex("#EEF1F3"), hex("#E2A27A"), hex("#C66A3A"), hex("#7A1E12")]
            },
            servers: sv.map(hex),
            sev: [
                (p("#F6DCD6", "#4A231D"), p("#7A1E12", "#F4B4A5")),
                (p("#F7E6CC", "#43341C"), p("#6E440D", "#F0CD8F")),
                (p("#E3E8EC", "#2C353F"), p("#34444F", "#C3CDD5")),
            ],
        }
    }

    pub fn server(&self, i: usize) -> Color32 {
        self.servers[i % self.servers.len()]
    }
}

/// Mescola due colori: a=0 -> c1, a=1 -> c2.
pub fn mix(c1: Color32, c2: Color32, a: f32) -> Color32 {
    let f = |x: u8, y: u8| (x as f32 * (1.0 - a) + y as f32 * a).round() as u8;
    Color32::from_rgb(f(c1.r(), c2.r()), f(c1.g(), c2.g()), f(c1.b(), c2.b()))
}

pub fn alpha(c: Color32, a: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), (a * 255.0) as u8)
}

pub fn level_of(r: f32) -> Option<usize> {
    if r.is_nan() || r < 0.0 {
        return None;
    }
    Some(if r >= 1.0 { 5 } else if r >= 0.9 { 4 } else if r >= 0.75 { 3 } else if r >= 0.55 { 2 } else if r >= 0.4 { 1 } else { 0 })
}

// --------------------------------------------------------------------------
// Caratteri: Avenir Next di sistema se presente (regolare, demi bold, condensato)
// --------------------------------------------------------------------------
pub fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let mut add = |name: &str, path: &str, index: u32| -> bool {
        match std::fs::read(path) {
            Ok(bytes) => {
                let mut fd = FontData::from_owned(bytes);
                fd.index = index;
                fonts.font_data.insert(name.to_string(), Arc::new(fd));
                true
            }
            Err(_) => false,
        }
    };
    let regular = add("avenir", "/System/Library/Fonts/Avenir Next.ttc", 7);
    let demi = add("avenir-demi", "/System/Library/Fonts/Avenir Next.ttc", 2);
    let cond = add("avenir-cond", "/System/Library/Fonts/Avenir Next Condensed.ttc", 5);
    let fallback = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    if regular {
        fonts.families.get_mut(&FontFamily::Proportional).unwrap().insert(0, "avenir".into());
    }
    let mut fam = |name: &str, first: Option<&str>| {
        let mut v: Vec<String> = first.map(|s| vec![s.to_string()]).unwrap_or_default();
        v.extend(fallback.iter().cloned());
        fonts.families.insert(FontFamily::Name(name.into()), v);
    };
    fam("bold", if demi { Some("avenir-demi") } else { None });
    fam("cond", if cond { Some("avenir-cond") } else { None });
    ctx.set_fonts(fonts);
}

pub fn bold() -> FontFamily {
    FontFamily::Name("bold".into())
}

pub fn cond() -> FontFamily {
    FontFamily::Name("cond".into())
}

pub fn fid(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

pub fn fid_bold(size: f32) -> FontId {
    FontId::new(size, bold())
}

pub fn fid_cond(size: f32) -> FontId {
    FontId::new(size, cond())
}

pub fn txt(s: impl Into<String>, size: f32, color: Color32) -> RichText {
    RichText::new(s).size(size).color(color)
}

pub fn txt_b(s: impl Into<String>, size: f32, color: Color32) -> RichText {
    RichText::new(s).size(size).color(color).family(bold())
}

// --------------------------------------------------------------------------
// Stile dei widget
// --------------------------------------------------------------------------
pub fn apply(ctx: &egui::Context, pal: &Pal) {
    let mut v = if pal.dark { Visuals::dark() } else { Visuals::light() };
    v.panel_fill = pal.ground;
    v.window_fill = pal.surface;
    v.extreme_bg_color = pal.surface;
    v.faint_bg_color = pal.soft;
    v.code_bg_color = pal.soft;
    v.override_text_color = Some(pal.ink);
    v.hyperlink_color = pal.ink;
    v.window_stroke = Stroke::new(1.0, pal.line);
    v.selection.bg_fill = pal.selbg;
    v.selection.stroke = Stroke::new(1.0, pal.ink);
    let r = CornerRadius::same(6);
    let w = &mut v.widgets;
    w.noninteractive.bg_fill = pal.surface;
    w.noninteractive.weak_bg_fill = pal.surface;
    w.noninteractive.bg_stroke = Stroke::new(1.0, pal.line);
    w.noninteractive.fg_stroke = Stroke::new(1.0, pal.ink);
    w.noninteractive.corner_radius = r;
    w.inactive.bg_fill = pal.surface;
    w.inactive.weak_bg_fill = pal.surface;
    w.inactive.bg_stroke = Stroke::new(1.0, pal.line2);
    w.inactive.fg_stroke = Stroke::new(1.0, pal.ink2);
    w.inactive.corner_radius = r;
    w.hovered.bg_fill = pal.soft;
    w.hovered.weak_bg_fill = pal.soft;
    w.hovered.bg_stroke = Stroke::new(1.0, pal.axis);
    w.hovered.fg_stroke = Stroke::new(1.5, pal.ink);
    w.hovered.corner_radius = r;
    w.active.bg_fill = pal.selbg;
    w.active.weak_bg_fill = pal.selbg;
    w.active.bg_stroke = Stroke::new(1.0, pal.ink);
    w.active.fg_stroke = Stroke::new(1.5, pal.ink);
    w.active.corner_radius = r;
    w.open = w.active.clone();
    ctx.set_visuals(v);
    ctx.global_style_mut(|s| {
        s.spacing.item_spacing = vec2(8.0, 6.0);
        s.spacing.button_padding = vec2(10.0, 5.0);
        s.spacing.interact_size.y = 28.0;
        s.spacing.window_margin = Margin::same(12);
        s.text_styles.insert(TextStyle::Body, fid(14.0));
        s.text_styles.insert(TextStyle::Button, fid(14.0));
        s.text_styles.insert(TextStyle::Small, fid(12.0));
        s.text_styles.insert(TextStyle::Heading, fid_bold(21.0));
    });
}
