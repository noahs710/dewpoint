use eframe::egui::{self, Color32, FontData, FontDefinitions, FontFamily, FontId, Shadow, Stroke, TextStyle};
use std::sync::Arc;

// "Liquid Glass" palette: deep cool ink under an aurora wallpaper, frosted white-alpha glass surfaces,
// acid-lime signature accent with aqua, violet and pink secondaries.

// A single active palette drives the renderer, the HUD, and the native egui controls.
// Theme identifiers are persisted independently of labels; unknown/legacy IDs use Aurora.
#[derive(Clone, Copy, Debug)]
pub struct ThemePalette {
    pub id: &'static str,
    pub name: &'static str,
    pub detail: &'static str,
    pub primary: Color32,
    pub secondary: Color32,
    pub iris: Color32,
    pub base: Color32,
    pub bottom: Color32,
    pub tint: Color32,
    pub blooms: [Color32; 3],
}

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}
macro_rules! palette {
    ($id:literal, $name:literal, $detail:literal, $p:expr, $s:expr, $i:expr,
     $base:expr, $bottom:expr, $tint:expr, $b1:expr, $b2:expr, $b3:expr) => {
        ThemePalette { id: $id, name: $name, detail: $detail, primary: rgb($p),
            secondary: rgb($s), iris: rgb($i), base: rgb($base), bottom: rgb($bottom),
            tint: rgb($tint), blooms: [rgb($b1), rgb($b2), rgb($b3)] }
    };
}
pub static THEMES: [ThemePalette; 16] = [
    palette!("aurora", "Dewpoint Aurora", "Signature lime / cool ink", 0xd3f57c, 0x79e8e4, 0xbca3ff, 0x06060c, 0x0b0a16, 0xe0ebff, 0x6270e8, 0x48b0be, 0xa978d5),
    palette!("nord", "Nordic Frost", "Nord-inspired glacial blue", 0x88d8e2, 0xb9dcea, 0xaebdeb, 0x0b1220, 0x162334, 0xd4e9f7, 0x5687a8, 0x598faa, 0x7b89b1),
    palette!("tokyo-night", "Tokyo Night", "Indigo city after rain", 0x9ebaff, 0x84e4f5, 0xd0adff, 0x0b1020, 0x171731, 0xe2ddff, 0x5369d7, 0x468aa6, 0x8857c7),
    palette!("mocha", "Mocha Dream", "Catppuccin-inspired pastels", 0xf5c2e7, 0x9ce6d4, 0xcbb0ff, 0x161222, 0x231a33, 0xf0dff7, 0xb67bbf, 0x63a7a0, 0x8064b0),
    palette!("dracula", "Night Ritual", "Dracula-inspired violet and mint", 0xc6a5ff, 0x82edbf, 0xff9edd, 0x100b1e, 0x1f1734, 0xf0e1ff, 0x744cb0, 0x53a08c, 0xae548e),
    palette!("solarized", "Solarized Deep", "Petrol glass and mellow amber", 0xf6d28d, 0x8cdad6, 0xaab7ff, 0x061b20, 0x0c272f, 0xd6eadf, 0x35848a, 0x426f8d, 0xb18a4b),
    palette!("gruvbox", "Retro Ember", "Gruvbox-inspired vintage warmth", 0xf9c377, 0xa6dcab, 0xe1a6d5, 0x1a120d, 0x2a1f15, 0xf5e6cf, 0xb47148, 0x6e9b69, 0xb48f48),
    palette!("oceanic", "Oceanic Glass", "Material-inspired midnight teal", 0x8cf2dd, 0x91cff8, 0xb8baff, 0x06141b, 0x10272f, 0xcee9eb, 0x387ca1, 0x40b39d, 0x5968b1),
    palette!("graphite", "Graphite", "Monochrome architectural glass", 0xe4e8ee, 0xc9d8e7, 0xc6c9d8, 0x0c0d10, 0x1a1c23, 0xe4e9ed, 0x606e86, 0x657580, 0x79808e),
    palette!("rose", "Rose Quartz", "Dusty rose and warm champagne", 0xffb8d3, 0xffdead, 0xe6baff, 0x190b17, 0x281827, 0xffe0ec, 0xc26389, 0xc88970, 0x9764b3),
    palette!("forest", "Forest Mist", "Botanical green and soft sage", 0xb5f1a1, 0x84d8c6, 0xe0dfa4, 0x08150f, 0x17281b, 0xe2f3df, 0x6aa85a, 0x399782, 0x869655),
    palette!("ember", "Ember Glass", "Burnished copper and honey", 0xffbc7c, 0xffdab0, 0xffa4b9, 0x190d0b, 0x2c1817, 0xffe8d8, 0xbc613f, 0xb68a48, 0xb35569),
    palette!("vaporwave", "Vaporwave", "Neon magenta / digital cyan", 0xffa5ea, 0x7ff1f1, 0xc3acff, 0x130b24, 0x25143b, 0xf3dcff, 0xbc48b6, 0x4eabb7, 0x7c56d1),
    palette!("lavender", "Lavender Haze", "Soft lilac and moonlight", 0xe1c1ff, 0xaedfdc, 0xc2b5fb, 0x121021, 0x221c34, 0xeddefa, 0x875fc5, 0x6aa9b2, 0x9d7ab3),
    palette!("sapphire", "Sapphire", "Electric blue / icy cyan", 0x9dc4ff, 0x7fe6ff, 0xa8b6ff, 0x070e21, 0x101d37, 0xe0edff, 0x3c6acb, 0x398fac, 0x5b70c5),
    palette!("jade", "Jade & Gold", "Polished jade and warm metal", 0xa7f2cc, 0xf2da8a, 0xa9d9ec, 0x081714, 0x162b25, 0xe0f0df, 0x3a9d75, 0xb59b4c, 0x5194a1),
];

pub fn theme_index(key: &str) -> usize {
    THEMES.iter().position(|p| p.id == key).unwrap_or(0)
}

thread_local! { static ACTIVE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) }; }
pub fn active_theme() -> &'static ThemePalette {
    ACTIVE.with(|slot| &THEMES[slot.get()])
}

pub fn primary() -> Color32 { active_theme().primary }
pub fn secondary() -> Color32 { active_theme().secondary }
pub fn iris() -> Color32 { active_theme().iris }
pub fn primary_hi() -> Color32 { mix(primary(), Color32::WHITE, 0.22) }
pub fn iris_hi() -> Color32 { mix(iris(), Color32::WHITE, 0.22) }
pub fn base_bg() -> Color32 { active_theme().base }
pub fn base_bottom() -> Color32 { active_theme().bottom }
fn tinted_glass(opacity: u8, whitening: f32) -> Color32 {
    let [r, g, b, _] = mix(active_theme().tint, Color32::WHITE, whitening).to_srgba_unmultiplied();
    Color32::from_rgba_unmultiplied(r, g, b, opacity)
}
pub fn glass_fill() -> Color32 { tinted_glass(23, 0.12) }
pub fn glass_fill_hi() -> Color32 { tinted_glass(34, 0.23) }
pub fn field_fill() -> Color32 { alpha(mix(base_bg(), Color32::BLACK, 0.22), 0.58) }
pub fn glass_border() -> Color32 { tinted_glass(48, 0.20) }
pub fn glass_border_soft() -> Color32 { tinted_glass(25, 0.08) }
pub fn hud_fill() -> Color32 { mix(base_bottom(), active_theme().tint, 0.035) }
pub fn hud_border() -> Color32 { active_theme().tint }

/// Activate this palette once per context change, not once per widget. The thread-local palette
/// is used only by custom paint, while egui context style is explicitly synchronized.
pub fn activate(ctx: &egui::Context, key: &str) -> bool {
    let index = theme_index(key);
    ACTIVE.with(|slot| slot.set(index));
    let id = egui::Id::new("dewpoint.active_theme");
    let changed = ctx.data_mut(|data| {
        let old = data.get_temp::<usize>(id);
        data.insert_temp(id, index);
        old != Some(index)
    });
    if changed { apply_theme_style(ctx); }
    changed
}

// ---- Text ----------------------------------------------------------------------------------
pub const TEXT: Color32 = Color32::from_rgb(247, 247, 252);
pub const MUTED: Color32 = Color32::from_rgb(196, 204, 222);
pub const DIM: Color32 = Color32::from_rgb(170, 180, 200);
/// Dark text on lime / bright fills.
pub const INK: Color32 = Color32::from_rgb(12, 17, 5);

// ---- Accents -------------------------------------------------------------------------------






pub const PINK: Color32 = Color32::from_rgb(255, 141, 199);
pub const MAGENTA: Color32 = Color32::from_rgb(255, 92, 176);
pub const GREEN: Color32 = Color32::from_rgb(95, 230, 160);
pub const GOLD: Color32 = Color32::from_rgb(255, 211, 110);
pub const RED: Color32 = Color32::from_rgb(255, 107, 125);
pub const BLUE: Color32 = Color32::from_rgb(111, 160, 255);
pub const SILVER: Color32 = Color32::from_rgb(203, 211, 232);
pub const BRONZE: Color32 = Color32::from_rgb(230, 160, 116);
pub const PLATINUM: Color32 = Color32::from_rgb(201, 191, 255);

/// Returns `c` at opacity `a` (scaled by any alpha `c` already carries). Works on translucent colors.
pub fn alpha(c: Color32, a: f32) -> Color32 {
    let [r, g, b, ca] = c.to_srgba_unmultiplied();
    let na = (ca as f32 / 255.0) * a.clamp(0.0, 1.0);
    Color32::from_rgba_unmultiplied(r, g, b, (na * 255.0).round() as u8)
}

/// Straight-alpha blend: interpolates RGB and alpha, so mixing a translucent glass color keeps its transparency.
pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let ua = a.to_srgba_unmultiplied();
    let ub = b.to_srgba_unmultiplied();
    let l = |i: usize| (ua[i] as f32 + (ub[i] as f32 - ua[i] as f32) * t).round().clamp(0.0, 255.0) as u8;
    Color32::from_rgba_unmultiplied(l(0), l(1), l(2), l(3))
}

pub fn hex(c: Color32) -> String {
    let [r, g, b, _] = c.to_srgba_unmultiplied();
    format!("#{:02X}{:02X}{:02X}", r, g, b)
}

fn family(name: &str) -> FontFamily {
    FontFamily::Name(name.into())
}

/// Space Grotesk Medium: brand / wordmark only.
pub fn sg(size: f32) -> FontId {
    FontId::new(size, family("SpaceGrotesk"))
}
/// Space Grotesk Bold: brand / wordmark only.
pub fn sg_bold(size: f32) -> FontId {
    FontId::new(size, family("SpaceGroteskBold"))
}
pub fn inter(size: f32) -> FontId {
    FontId::new(size, family("Inter"))
}
pub fn inter_med(size: f32) -> FontId {
    FontId::new(size, family("InterMedium"))
}
/// Inter SemiBold: headings and primary button labels.
pub fn inter_semi(size: f32) -> FontId {
    FontId::new(size, family("InterSemiBold"))
}
pub fn mono(size: f32) -> FontId {
    FontId::new(size, family("Mono"))
}
pub fn mono_bold(size: f32) -> FontId {
    FontId::new(size, family("MonoBold"))
}
pub fn icon(size: f32) -> FontId {
    FontId::new(size, family("phosphor"))
}
pub fn icon_fill(size: f32) -> FontId {
    FontId::new(size, family("phosphor_fill"))
}

pub fn grade_color(grade: &str) -> Color32 {
    match grade {
        "S+" => primary(),
        "S" => secondary(),
        "A" => GREEN,
        "B" => iris(),
        "C" => GOLD,
        "-" => MUTED,
        _ => RED,
    }
}

pub fn tier_color(tier: dewpoint_core::achievements::Tier) -> Color32 {
    use dewpoint_core::achievements::Tier;
    match tier {
        Tier::Bronze => BRONZE,
        Tier::Silver => SILVER,
        Tier::Gold => GOLD,
        Tier::Platinum => PLATINUM,
    }
}

/// Thermal gradient: cool aqua -> acid lime -> warm gold -> hot orchid pink.
pub fn temp_color(t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    if t < 0.33 {
        mix(secondary(), primary(), t / 0.33)
    } else if t < 0.68 {
        mix(primary(), GOLD, (t - 0.33) / 0.35)
    } else {
        mix(GOLD, PINK, (t - 0.68) / 0.32)
    }
}

/// State colour for pills and gauges.
pub fn state_color(state: dewpoint_core::fields::OpState, _heating: bool) -> Color32 {
    use dewpoint_core::fields::OpState::*;
    match state {
        Active | Heating => primary(),
        Preheat | Fade => GOLD,
        Idle | TempSelect => secondary(),
        Sleep | CoolDown => iris(),
        Off => DIM,
        _ => MUTED,
    }
}

pub fn glass_shadow() -> Shadow {
    Shadow { offset: [0, 8], blur: 32, spread: 0, color: Color32::from_black_alpha(40) }
}

pub fn install(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let add = |fonts: &mut FontDefinitions, name: &str, bytes: &'static [u8]| {
        fonts.font_data.insert(name.to_string(), Arc::new(FontData::from_static(bytes)));
    };
    add(&mut fonts, "Inter", include_bytes!("../../../assets/fonts/Inter-Regular.ttf"));
    add(&mut fonts, "InterMedium", include_bytes!("../../../assets/fonts/Inter-Medium.ttf"));
    add(&mut fonts, "InterSemiBold", include_bytes!("../../../assets/fonts/Inter-SemiBold.ttf"));
    add(&mut fonts, "SpaceGrotesk", include_bytes!("../../../assets/fonts/SpaceGrotesk-Medium.ttf"));
    add(&mut fonts, "SpaceGroteskSemi", include_bytes!("../../../assets/fonts/SpaceGrotesk-SemiBold.ttf"));
    add(&mut fonts, "SpaceGroteskBold", include_bytes!("../../../assets/fonts/SpaceGrotesk-Bold.ttf"));
    add(&mut fonts, "JetBrainsMono", include_bytes!("../../../assets/fonts/JetBrainsMono-Medium.ttf"));
    add(&mut fonts, "JetBrainsMonoBold", include_bytes!("../../../assets/fonts/JetBrainsMono-Bold.ttf"));
    egui_phosphor::add_font_bytes_as_family(&mut fonts, "phosphor", egui_phosphor::Variant::Regular.font_bytes());
    egui_phosphor::add_font_bytes_as_family(&mut fonts, "phosphor_fill", egui_phosphor::Variant::Fill.font_bytes());

    let emoji = vec!["egui-icons".to_string()];
    let with = |extra: &[&str]| -> Vec<String> {
        let mut v: Vec<String> = extra.iter().map(|s| s.to_string()).collect();
        v.push("phosphor".into());
        v.extend(emoji.clone());
        v
    };
    fonts.families.insert(FontFamily::Proportional, with(&["Inter"]));
    fonts.families.insert(family("Inter"), with(&["Inter"]));
    fonts.families.insert(family("InterMedium"), with(&["InterMedium"]));
    fonts.families.insert(family("InterSemiBold"), with(&["InterSemiBold", "InterMedium"]));
    fonts.families.insert(family("SpaceGrotesk"), with(&["SpaceGrotesk"]));
    fonts.families.insert(family("SpaceGroteskBold"), with(&["SpaceGroteskBold", "SpaceGroteskSemi"]));
    fonts.families.insert(family("Mono"), with(&["JetBrainsMono"]));
    fonts.families.insert(family("MonoBold"), with(&["JetBrainsMonoBold", "JetBrainsMono"]));
    fonts.families.insert(FontFamily::Monospace, with(&["JetBrainsMono"]));
    fonts.families.insert(family("phosphor_fill"), with(&["phosphor_fill"]));
    ctx.set_fonts(fonts);

    activate(ctx, "aurora");
}

fn apply_theme_style(ctx: &egui::Context) {
    ctx.set_theme(egui::ThemePreference::Dark);
    let mut style = (*ctx.style_of(egui::Theme::Dark)).clone();
    style.text_styles = [
        (TextStyle::Heading, inter_semi(22.0)),
        (TextStyle::Body, inter(14.0)),
        (TextStyle::Button, inter_semi(13.5)),
        (TextStyle::Small, inter(12.0)),
        (TextStyle::Monospace, mono(12.5)),
    ]
    .into();
    let v = &mut style.visuals;
    *v = egui::Visuals::dark();
    v.panel_fill = base_bg();
    v.window_fill = mix(base_bottom(), active_theme().tint, 0.075);
    v.window_stroke = Stroke::new(1.0, glass_border());
    v.window_corner_radius = egui::CornerRadius::same(22);
    v.menu_corner_radius = egui::CornerRadius::same(16);
    v.extreme_bg_color = field_fill();
    v.text_edit_bg_color = Some(field_fill());
    v.faint_bg_color = glass_fill_hi();
    v.selection.bg_fill = alpha(primary(), 0.26);
    v.selection.stroke = Stroke::new(1.0, alpha(primary(), 0.85));
    v.hyperlink_color = secondary();
    v.warn_fg_color = GOLD;
    v.error_fg_color = RED;
    v.disabled_alpha = 0.60;
    v.slider_trailing_fill = true;
    v.handle_shape = egui::style::HandleShape::Circle;
    v.window_shadow = Shadow { offset: [0, 18], blur: 46, spread: 0, color: Color32::from_black_alpha(128) };
    v.popup_shadow = Shadow { offset: [0, 8], blur: 24, spread: 0, color: Color32::from_black_alpha(112) };

    let soft = tinted_glass(17, 0.25);
    let soft_hi = tinted_glass(33, 0.32);
    let edge = tinted_glass(39, 0.25);
    let edge_hi = tinted_glass(70, 0.40);
    let w = &mut v.widgets;
    w.noninteractive.bg_fill = glass_fill();
    w.noninteractive.weak_bg_fill = glass_fill();
    w.noninteractive.bg_stroke = Stroke::new(1.0, glass_border());
    w.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
    w.noninteractive.corner_radius = egui::CornerRadius::same(16);
    w.noninteractive.expansion = 0.0;
    w.inactive.bg_fill = soft;
    w.inactive.weak_bg_fill = soft;
    w.inactive.bg_stroke = Stroke::new(1.0, edge);
    w.inactive.fg_stroke = Stroke::new(1.0, TEXT);
    w.inactive.corner_radius = egui::CornerRadius::same(12);
    w.inactive.expansion = 0.0;
    w.hovered.bg_fill = soft_hi;
    w.hovered.weak_bg_fill = soft_hi;
    w.hovered.bg_stroke = Stroke::new(1.0, edge_hi);
    w.hovered.fg_stroke = Stroke::new(1.0, Color32::WHITE);
    w.hovered.corner_radius = egui::CornerRadius::same(12);
    w.hovered.expansion = 0.0;
    w.active.bg_fill = alpha(primary(), 0.24);
    w.active.weak_bg_fill = alpha(primary(), 0.20);
    w.active.bg_stroke = Stroke::new(1.0, alpha(primary(), 0.80));
    w.active.fg_stroke = Stroke::new(1.0, Color32::WHITE);
    w.active.corner_radius = egui::CornerRadius::same(12);
    w.active.expansion = 0.0;
    w.open.bg_fill = soft_hi;
    w.open.weak_bg_fill = soft_hi;
    w.open.bg_stroke = Stroke::new(1.0, edge_hi);
    w.open.fg_stroke = Stroke::new(1.0, Color32::WHITE);
    w.open.corner_radius = egui::CornerRadius::same(12);
    w.open.expansion = 0.0;

    style.spacing.item_spacing = egui::vec2(12.0, 12.0);
    style.spacing.button_padding = egui::vec2(16.0, 9.0);
    style.spacing.window_margin = egui::Margin::same(18);
    style.spacing.menu_margin = egui::Margin::same(10);
    style.spacing.combo_width = 160.0;
    style.spacing.interact_size = egui::vec2(40.0, 34.0);
    style.spacing.slider_width = 180.0;
    style.spacing.slider_rail_height = 5.0;
    style.interaction.selectable_labels = false;
    let mut scroll = egui::style::ScrollStyle::floating();
    scroll.bar_width = 8.0;
    scroll.floating_width = 3.5;
    scroll.handle_min_length = 32.0;
    scroll.floating_allocated_width = 0.0;
    scroll.foreground_color = true;
    scroll.dormant_handle_opacity = 0.0;
    scroll.active_handle_opacity = 0.26;
    scroll.interact_handle_opacity = 0.64;
    scroll.dormant_background_opacity = 0.0;
    scroll.active_background_opacity = 0.0;
    scroll.interact_background_opacity = 0.06;
    style.spacing.scroll = scroll;
    ctx.set_style_of(egui::Theme::Dark, style.clone());
    ctx.set_style_of(egui::Theme::Light, style);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn catalogue_has_sixteen_distinct_stable_palettes() {
        let ids: std::collections::HashSet<_> = THEMES.iter().map(|t|t.id).collect();
        let accents: std::collections::HashSet<_> = THEMES.iter().map(|t|t.primary.to_array()).collect();
        assert_eq!(ids.len(),16);
        assert_eq!(accents.len(),16);
        assert_eq!(theme_index(""),0);
        assert_eq!(theme_index("unknown"),0);
        for (i,t) in THEMES.iter().enumerate() { assert_eq!(theme_index(t.id),i); }
    }
    #[test]
    fn palette_changes_update_custom_colors_and_native_style() {
        let ctx=egui::Context::default();
        assert!(activate(&ctx,"forest"));
        assert_eq!(primary(),THEMES[10].primary);
        assert_eq!(ctx.global_style().visuals.panel_fill,THEMES[10].base);
        assert!(!activate(&ctx,"forest"));
        assert!(activate(&ctx,"removed_theme"));
        assert_eq!(active_theme().id,"aurora");
        assert_eq!(ctx.global_style().visuals.panel_fill,THEMES[0].base);
    }
}
