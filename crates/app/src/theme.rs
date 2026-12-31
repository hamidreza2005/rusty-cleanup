//! The look: neutral surfaces, one accent colour, the system's own font.

use eframe::egui::{
    self, Button, Color32, Context, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, RichText,
    Shadow, Stroke, TextStyle, Theme, Ui, Visuals, vec2,
};
use std::path::PathBuf;
use std::sync::Arc;

pub struct Palette {
    pub page: Color32,
    pub side: Color32,
    /// Buttons, menus and dialogs.
    pub raised: Color32,
    pub hover: Color32,
    pub line: Color32,
    pub text: Color32,
    pub weak: Color32,
    /// Bars and ticks.
    pub accent: Color32,
    pub good: Color32,
    pub warning: Color32,
    pub danger: Color32,
}

const fn hex(c: u32) -> Color32 {
    Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8)
}

const DARK: Palette = Palette {
    page: hex(0x18191b),
    side: hex(0x121315),
    raised: hex(0x222427),
    hover: hex(0x26282c),
    line: hex(0x2c2e33),
    text: hex(0xe4e5e8),
    weak: hex(0x92969e),
    accent: hex(0x338ced),
    good: hex(0x4ccf5f),
    warning: hex(0xfbb315),
    danger: hex(0xff8a8a),
};

const LIGHT: Palette = Palette {
    page: hex(0xffffff),
    side: hex(0xf6f6f7),
    raised: hex(0xffffff),
    hover: hex(0xeeeff1),
    line: hex(0xdfe0e4),
    text: hex(0x1b1c1f),
    weak: hex(0x646870),
    accent: hex(0x257de0),
    good: hex(0x006c10),
    warning: hex(0x8a5a00),
    danger: hex(0xb02022),
};

/// Fills of the two buttons that matter. White text is readable on both.
const PRIMARY: Color32 = hex(0x1f6bcb);
const DESTRUCTIVE: Color32 = hex(0xc0353a);

pub fn palette(ui: &Ui) -> &'static Palette {
    if ui.visuals().dark_mode { &DARK } else { &LIGHT }
}

pub fn install(ctx: &Context) {
    ctx.set_fonts(fonts());
    for (theme, p) in [(Theme::Dark, &DARK), (Theme::Light, &LIGHT)] {
        ctx.style_mut_of(theme, |s| {
            s.visuals = visuals(theme, p);
            s.text_styles = [
                (TextStyle::Small, 12.0),
                (TextStyle::Body, 13.5),
                (TextStyle::Button, 13.5),
                (TextStyle::Heading, 21.0),
            ]
            .map(|(style, size)| (style, FontId::proportional(size)))
            .into_iter()
            .chain([(TextStyle::Monospace, FontId::monospace(13.0))])
            .collect();
            s.spacing.item_spacing = vec2(8.0, 6.0);
            s.spacing.button_padding = vec2(12.0, 5.0);
            s.spacing.interact_size.y = 28.0;
            s.spacing.menu_margin = Margin::same(6);
            s.spacing.scroll.bar_width = 8.0;
        });
    }
}

fn visuals(theme: Theme, p: &Palette) -> Visuals {
    let mut v = theme.default_visuals();
    v.panel_fill = p.page;
    v.window_fill = p.raised;
    v.window_stroke = Stroke::new(1.0, p.line);
    v.window_corner_radius = CornerRadius::same(12);
    v.menu_corner_radius = CornerRadius::same(8);
    v.window_shadow = Shadow { offset: [0, 12], blur: 40, spread: 0, color: Color32::from_black_alpha(70) };
    v.popup_shadow = Shadow { offset: [0, 4], blur: 16, spread: 0, color: Color32::from_black_alpha(50) };
    v.faint_bg_color = p.hover;
    v.extreme_bg_color = p.side;
    v.weak_text_color = Some(p.weak);
    v.hyperlink_color = p.accent;
    v.selection.bg_fill = p.page.lerp_to_gamma(p.accent, 0.28);
    v.selection.stroke = Stroke::new(1.0, p.text);
    v.table.hovered_row_fill = Some(p.hover);
    v.table.selected_row_fill = Some(p.page.lerp_to_gamma(p.accent, 0.20));
    v.table.resize_stroke = Some(Stroke::NONE);
    v.table.corner_radius = CornerRadius::same(6);
    v.table.striped = false;
    v.indent_has_left_vline = false;
    let w = &mut v.widgets;
    for (state, fill, line) in [
        (&mut w.noninteractive, p.page, p.line),
        (&mut w.inactive, p.raised, p.line),
        (&mut w.hovered, p.hover, p.weak.gamma_multiply(0.5)),
        (&mut w.active, p.line, p.weak),
        (&mut w.open, p.hover, p.line),
    ] {
        state.bg_fill = fill;
        state.weak_bg_fill = fill;
        state.bg_stroke = Stroke::new(1.0, line);
        state.fg_stroke = Stroke::new(1.0, p.text);
        state.corner_radius = CornerRadius::same(6);
        state.expansion = 0.0;
    }
    v
}

fn bold_family() -> FontFamily {
    FontFamily::Name("bold".into())
}

/// The system's interface font if it can be found, otherwise egui's own.
fn fonts() -> FontDefinitions {
    let mut defs = FontDefinitions::default();
    let folder = std::env::var_os("WINDIR").map(|w| PathBuf::from(w).join("Fonts"));
    let mut load = |file: &str| {
        let data = std::fs::read(folder.as_ref()?.join(file)).ok()?;
        defs.font_data.insert(file.into(), Arc::new(FontData::from_owned(data)));
        Some(file.to_string())
    };
    let (regular, bold) = (load("segoeui.ttf"), load("seguisb.ttf"));
    let fallback = defs.families[&FontFamily::Proportional].clone();
    let with = |first: Option<String>| first.into_iter().chain(fallback.iter().cloned()).collect::<Vec<_>>();
    defs.families.insert(bold_family(), with(bold.or_else(|| regular.clone())));
    defs.families.insert(FontFamily::Proportional, with(regular));
    defs
}

pub fn bold_font(size: f32) -> FontId {
    FontId::new(size, bold_family())
}

pub fn bold(text: impl Into<String>) -> RichText {
    RichText::new(text).family(bold_family())
}

/// The one thing a screen is for.
pub fn primary(text: &str) -> Button<'_> {
    primary_with(bold(text).color(Color32::WHITE))
}

/// [`primary`] with text that is already styled.
pub fn primary_with<'a>(text: impl Into<egui::WidgetText>) -> Button<'a> {
    Button::new(text.into()).fill(PRIMARY).stroke(Stroke::NONE)
}

/// A button whose click can't be undone.
pub fn destructive(text: &str) -> Button<'_> {
    Button::new(bold(text).color(Color32::WHITE)).fill(DESTRUCTIVE).stroke(Stroke::NONE)
}

/// A button without a box until the pointer is on it.
pub fn quiet(text: &str) -> Button<'_> {
    Button::new(text).frame_when_inactive(false)
}

/// Space around a page or panel.
pub fn padded(fill: Color32, x: i8, y: i8) -> egui::Frame {
    egui::Frame::new().fill(fill).inner_margin(Margin::symmetric(x, y))
}
