//! Colours and themes, shared by Spec64, ServiceScope and NLightin.
//!
//! Neutral greys plus one accent: blue #4CC2FF (or the user's colour / monochrome).
//! The UI never uses hex colours directly: it reads the semantic roles of
//! [`ThemeColors`], which every app copies into its Slint `Theme` global.

/// Which set of neutral greys an app uses. ServiceScope's dark theme is a step lighter.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Neutrals {
    /// Spec64 and NLightin: near-black window, panels one step lighter.
    Scope,
    /// ServiceScope: window dark grey, cards one step lighter.
    Service,
}

/// The neutral surfaces of one theme.
#[derive(Clone, Copy, Debug)]
pub struct Neutral {
    pub bg: &'static str,
    pub card: &'static str,
    pub hover: &'static str,
    pub fill: &'static str,
    pub divider: &'static str,
    pub text: &'static str,
    pub secondary: &'static str,
    pub tertiary: &'static str,
    pub toast: &'static str,
    pub on_toast: &'static str,
    pub red: &'static str,
    pub orange: &'static str,
    pub green: &'static str,
    pub red_bar: &'static str,
    pub orange_bar: &'static str,
}

const LIGHT: Neutral = Neutral {
    bg: "#F2F2F2", card: "#FFFFFF", hover: "#F7F7F7", fill: "#E6E6E6",
    divider: "#EBEBEB", text: "#1A1A1A", secondary: "#6E6E6E",
    tertiary: "#8E8E8E", toast: "#333333", on_toast: "#FFFFFF",
    red: "#D92D20", orange: "#B25400", green: "#0E8A4C",
    red_bar: "#F5483B", orange_bar: "#FF9500",
};

const DARK_SCOPE: Neutral = Neutral {
    bg: "#141414", card: "#1C1C1C", hover: "#242424", fill: "#2A2A2A",
    divider: "#2E2E2E", text: "#E8E8E8", secondary: "#A3A3A3",
    tertiary: "#8E8E8E", toast: "#E6E6E6", on_toast: "#111111",
    red: "#FF6B60", orange: "#FFA94D", green: "#3DDC84",
    red_bar: "#FF5A4E", orange_bar: "#FF9F0A",
};

const DARK_SERVICE: Neutral = Neutral {
    bg: "#1C1C1C", card: "#2C2C2C", hover: "#323232", fill: "#3A3A3A",
    divider: "#3A3A3A", text: "#F2F2F2", secondary: "#AEAEAE",
    ..DARK_SCOPE
};

pub fn neutral(set: Neutrals, dark: bool) -> &'static Neutral {
    match (set, dark) {
        (_, false) => &LIGHT,
        (Neutrals::Scope, true) => &DARK_SCOPE,
        (Neutrals::Service, true) => &DARK_SERVICE,
    }
}

/// The scheme's accent: the Windows 11 blue. The palette deepens it on the light theme.
pub const BLUE: &str = "#4CC2FF";
/// Settings "accent_color": follow the Windows accent colour.
pub const WINDOWS: &str = "windows";

/// The accent of one theme: fills and bars, text drawn on them, accent-coloured text.
#[derive(Clone, Debug, PartialEq)]
pub struct Accent {
    pub primary: String,
    pub on_primary: String,
    pub text: String,
}

/// Accent for the light and the dark theme.
#[derive(Clone, Debug, PartialEq)]
pub struct Palette {
    pub light: Accent,
    pub dark: Accent,
    /// The colour the look (look.rs) builds its scheme from.
    pub seed: String,
    /// Black-and-white accent.
    pub mono: bool,
}

fn mono() -> Palette {
    Palette {
        light: Accent { primary: "#111111".into(), on_primary: "#FFFFFF".into(), text: "#111111".into() },
        dark: Accent { primary: "#FFFFFF".into(), on_primary: "#111111".into(), text: "#FFFFFF".into() },
        seed: BLUE.into(),
        mono: true,
    }
}

// ---------------------------------------------------------------------------
//  Custom accent: any colour, made readable on both themes
// ---------------------------------------------------------------------------

/// "#RRGGBB" (upper case) from "89cff0" / "#89CFF0" / "#8CF", or None.
pub fn valid_hex(text: &str) -> Option<String> {
    let t = text.trim().trim_start_matches('#');
    let t: String = if t.chars().count() == 3 { t.chars().flat_map(|c| [c, c]).collect() } else { t.to_string() };
    if t.len() == 6 && t.chars().all(|c| c.is_ascii_hexdigit()) {
        Some(format!("#{}", t.to_ascii_uppercase()))
    } else {
        None
    }
}

pub fn hex_to_rgb(h: &str) -> (u8, u8, u8) {
    let h = h.trim_start_matches('#');
    let p = |i: usize| h.get(i..i + 2).and_then(|s| u8::from_str_radix(s, 16).ok()).unwrap_or(0);
    (p(0), p(2), p(4))
}

/// Python's round(): halves go to the even neighbour.
pub fn py_round(v: f64) -> f64 {
    let r = v.round();
    if (v - v.trunc()).abs() == 0.5 { 2.0 * (v / 2.0).round() } else { r }
}

pub fn rgb_to_hex(r: f64, g: f64, b: f64) -> String {
    let c = |v: f64| py_round(v).clamp(0.0, 255.0) as u8;
    format!("#{:02X}{:02X}{:02X}", c(r), c(g), c(b))
}

fn luminance(h: &str) -> f64 {
    let lin = |c: u8| {
        let c = c as f64 / 255.0;
        if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    };
    let (r, g, b) = hex_to_rgb(h);
    0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b)
}

/// WCAG contrast ratio of two colours.
pub fn contrast(a: &str, b: &str) -> f64 {
    let (la, lb) = (luminance(a), luminance(b));
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

/// `a` moved toward `b` by t (0..1), per sRGB channel.
pub fn mix_pub(a: &str, b: &str, t: f64) -> String {
    mix(a, b, t)
}

fn mix(a: &str, b: &str, t: f64) -> String {
    let (ar, ag, ab) = hex_to_rgb(a);
    let (br, bg, bb) = hex_to_rgb(b);
    let m = |x: u8, y: u8| x as f64 + (y as f64 - x as f64) * t;
    rgb_to_hex(m(ar, br), m(ag, bg), m(ab, bb))
}

/// `color` moved towards white / black just enough to reach `ratio` on every surface.
fn readable(color: &str, surfaces: &[&str], toward: &str, ratio: f64) -> String {
    for i in 0..=40 {
        let c = mix(color, toward, i as f64 / 40.0);
        if surfaces.iter().all(|s| contrast(&c, s) >= ratio) {
            return c;
        }
    }
    toward.to_string()
}

/// Palette from one colour. Fills and bars keep 3:1 on the window and cards, accent
/// text 4.5:1: too dark a colour is lifted on the dark theme, too light a one deepened
/// on the light theme.
pub fn custom_palette(color: &str, set: Neutrals) -> Palette {
    let make = |dark: bool, toward: &str| {
        let n = neutral(set, dark);
        let surfaces = [n.bg, n.card];
        let primary = readable(color, &surfaces, toward, 3.0);
        let on = if contrast(&primary, "#FFFFFF") >= contrast(&primary, "#111111") { "#FFFFFF" } else { "#111111" };
        Accent { on_primary: on.into(), text: readable(color, &surfaces, toward, 4.5), primary }
    };
    Palette { light: make(false, "#000000"), dark: make(true, "#FFFFFF"), seed: color.into(), mono: false }
}

/// The Windows accent colour (Settings → Personalisation → Colours) as #RRGGBB, or None.
#[cfg(not(windows))]
pub fn windows_accent() -> Option<String> {
    None
}

/// The Windows accent colour (Settings → Personalisation → Colours) as #RRGGBB, or None.
#[cfg(windows)]
pub fn windows_accent() -> Option<String> {
    use winreg::RegKey;
    use winreg::enums::HKEY_CURRENT_USER;
    let key = RegKey::predef(HKEY_CURRENT_USER).open_subkey(r"Software\Microsoft\Windows\DWM").ok()?;
    for (name, abgr) in [("AccentColor", true), ("ColorizationColor", false)] {
        let Ok(v) = key.get_value::<u32, _>(name) else { continue };
        let (r, g, b) = if abgr {
            (v & 0xFF, v >> 8 & 0xFF, v >> 16 & 0xFF) // 0xAABBGGRR
        } else {
            (v >> 16 & 0xFF, v >> 8 & 0xFF, v & 0xFF) // 0xAARRGGBB
        };
        return Some(rgb_to_hex(r as f64, g as f64, b as f64));
    }
    None
}

/// The colour the "colour" scheme is built from: a #RRGGBB, or the system accent (Windows
/// accent / GTK theme accent) for "" and "windows"; None falls back to the scheme's blue.
pub fn accent_source(accent_color: &str) -> Option<String> {
    // "" (the scheme colour) and "windows" follow the system accent (look.rs).
    if accent_color.is_empty() || accent_color == WINDOWS { crate::look::system_accent() } else { valid_hex(accent_color) }
}

/// Settings ("accent", "accent_color") -> palette.
pub fn palette_for(accent: &str, accent_color: &str, set: Neutrals) -> Palette {
    if accent == "mono" {
        return mono();
    }
    let color = accent_source(accent_color).unwrap_or_else(|| BLUE.to_string());
    custom_palette(&color, set)
}

/// The semantic colour roles the UI uses (palettes.C in the Python apps).
#[derive(Clone, Debug)]
pub struct ThemeColors {
    pub dark: bool,
    /// Fluent (Windows) or Material (Linux) shapes and motion, see look.rs.
    pub fluent: bool,
    pub accent_container: String,
    pub on_accent_container: String,
    pub selected: String,
    pub on_selected: String,
    pub surface_high: String,
    pub stroke: String,
    pub bg: String,
    pub card: String,
    pub hover: String,
    pub fill: String,
    pub divider: String,
    pub text: String,
    pub secondary: String,
    pub tertiary: String,
    pub accent: String,
    pub on_accent: String,
    pub accent_text: String,
    pub red: String,
    pub orange: String,
    pub green: String,
    pub bar_system: String,
    pub bar_service: String,
    pub bar_user: String,
    pub toast: String,
    pub on_toast: String,
}

/// Roles for one mode; this is the only place hex colours meet the UI.
pub fn theme_colors(palette: &Palette, set: Neutrals, dark: bool) -> ThemeColors {
    // Surfaces, text and accent come from the platform's look; the status colours stay.
    let n = neutral(set, dark);
    let r = crate::look::roles(&palette.seed, dark, palette.mono);
    ThemeColors {
        dark,
        fluent: crate::look::is_fluent(),
        bg: r.bg,
        card: r.card,
        hover: r.hover,
        fill: r.fill,
        divider: r.divider,
        text: r.text,
        secondary: r.secondary,
        tertiary: r.tertiary,
        bar_user: r.accent.clone(),
        accent: r.accent,
        on_accent: r.on_accent,
        accent_text: r.accent_text,
        accent_container: r.accent_container,
        on_accent_container: r.on_accent_container,
        selected: r.selected,
        on_selected: r.on_selected,
        surface_high: r.surface_high,
        stroke: r.stroke,
        red: r.red,
        orange: n.orange.into(),
        green: n.green.into(),
        bar_system: n.red_bar.into(),
        bar_service: n.orange_bar.into(),
        toast: r.toast,
        on_toast: r.on_toast,
    }
}

/// "#RRGGBB" -> Slint colour.
pub fn color(hex: &str) -> slint::Color {
    let (r, g, b) = hex_to_rgb(hex);
    slint::Color::from_rgb_u8(r, g, b)
}

/// Copy [`ThemeColors`] into an app's Slint `Theme` global (every app generates its own type).
#[macro_export]
macro_rules! apply_theme_colors {
    ($theme:expr, $c:expr) => {{
        let t = $theme;
        let c = $c;
        let col = |h: &str| $crate::palette::color(h);
        t.set_dark(c.dark);
        t.set_fluent(c.fluent);
        t.set_accent_container(col(&c.accent_container));
        t.set_on_accent_container(col(&c.on_accent_container));
        t.set_selected(col(&c.selected));
        t.set_on_selected(col(&c.on_selected));
        t.set_surface_high(col(&c.surface_high));
        t.set_stroke(col(&c.stroke));
        t.set_bg(col(&c.bg));
        t.set_card(col(&c.card));
        t.set_hover(col(&c.hover));
        t.set_fill(col(&c.fill));
        t.set_divider(col(&c.divider));
        t.set_text(col(&c.text));
        t.set_secondary(col(&c.secondary));
        t.set_tertiary(col(&c.tertiary));
        t.set_accent(col(&c.accent));
        t.set_on_accent(col(&c.on_accent));
        t.set_accent_text(col(&c.accent_text));
        t.set_red(col(&c.red));
        t.set_orange(col(&c.orange));
        t.set_green(col(&c.green));
        t.set_bar_system(col(&c.bar_system));
        t.set_bar_service(col(&c.bar_service));
        t.set_bar_user(col(&c.bar_user));
        t.set_toast(col(&c.toast));
        t.set_on_toast(col(&c.on_toast));
    }};
}

/// True when the desktop prefers dark apps (GNOME / GTK colour scheme, or a "-dark"
/// GTK theme). Without a desktop setting: dark.
#[cfg(not(windows))]
pub fn system_dark() -> bool {
    let get = |key: &str| {
        std::process::Command::new("gsettings")
            .args(["get", "org.gnome.desktop.interface", key])
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().trim_matches('\'').to_lowercase())
    };
    match get("color-scheme").as_deref() {
        Some("prefer-dark") => return true,
        Some("prefer-light") => return false,
        _ => {}
    }
    if let Some(theme) = std::env::var("GTK_THEME").ok().or_else(|| get("gtk-theme")) {
        return theme.to_lowercase().contains("dark");
    }
    true
}

/// True when Windows apps use the dark theme (Settings → Personalisation → Colours).
#[cfg(windows)]
pub fn system_dark() -> bool {
    use winreg::RegKey;
    use winreg::enums::HKEY_CURRENT_USER;
    RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize")
        .and_then(|k| k.get_value::<u32, _>("AppsUseLightTheme"))
        .map(|v| v == 0)
        .unwrap_or(false)
}

/// Settings "mode" (light | dark | system) -> dark?
pub fn mode_is_dark(mode: &str) -> bool {
    match mode {
        "light" => false,
        "dark" => true,
        _ => system_dark(),
    }
}

// ---------------------------------------------------------------------------
//  HSV (colorsys) — used by the colour pickers
// ---------------------------------------------------------------------------

/// colorsys.rgb_to_hsv on 0..1 components -> (h 0..1, s, v).
pub fn rgb_to_hsv(r: f64, g: f64, b: f64) -> (f64, f64, f64) {
    let maxc = r.max(g).max(b);
    let minc = r.min(g).min(b);
    let v = maxc;
    if minc == maxc {
        return (0.0, 0.0, v);
    }
    let s = (maxc - minc) / maxc;
    let rc = (maxc - r) / (maxc - minc);
    let gc = (maxc - g) / (maxc - minc);
    let bc = (maxc - b) / (maxc - minc);
    let h = if r == maxc {
        bc - gc
    } else if g == maxc {
        2.0 + rc - bc
    } else {
        4.0 + gc - rc
    };
    ((h / 6.0).rem_euclid(1.0), s, v)
}

/// colorsys.hsv_to_rgb with h 0..1 -> 0..1 components.
pub fn hsv_to_rgb(h: f64, s: f64, v: f64) -> (f64, f64, f64) {
    if s == 0.0 {
        return (v, v, v);
    }
    let i = (h * 6.0).floor();
    let f = h * 6.0 - i;
    let p = v * (1.0 - s);
    let q = v * (1.0 - s * f);
    let t = v * (1.0 - s * (1.0 - f));
    match (i as i64).rem_euclid(6) {
        0 => (v, t, p),
        1 => (q, v, p),
        2 => (p, v, t),
        3 => (p, q, v),
        4 => (t, p, v),
        _ => (v, p, q),
    }
}

/// "#RRGGBB" -> (hue degrees 0..360, saturation 0..1, value 0..1).
pub fn hex_to_hsv(h: &str) -> (f64, f64, f64) {
    let (r, g, b) = hex_to_rgb(h);
    let (hh, s, v) = rgb_to_hsv(r as f64 / 255.0, g as f64 / 255.0, b as f64 / 255.0);
    (hh * 360.0, s, v)
}

/// (hue degrees, saturation, value) -> "#RRGGBB".
pub fn hsv_to_hex(hue: f64, sat: f64, val: f64) -> String {
    let (r, g, b) = hsv_to_rgb(hue.rem_euclid(360.0) / 360.0, sat, val);
    rgb_to_hex(r * 255.0, g * 255.0, b * 255.0)
}

/// Every channel times k.
pub fn scale(h: &str, k: f64) -> String {
    let (r, g, b) = hex_to_rgb(h);
    rgb_to_hex(r as f64 * k, g as f64 * k, b as f64 * k)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_forms() {
        assert_eq!(valid_hex("89cff0").as_deref(), Some("#89CFF0"));
        assert_eq!(valid_hex("#8CF").as_deref(), Some("#88CCFF"));
        assert_eq!(valid_hex("#12"), None);
        assert_eq!(valid_hex("zzzzzz"), None);
    }

    #[test]
    fn blue_is_deepened_on_light_and_kept_on_dark() {
        let p = custom_palette(BLUE, Neutrals::Scope);
        assert_eq!(p.dark.primary, BLUE);
        assert_ne!(p.light.primary, BLUE);
        assert!(contrast(&p.light.primary, "#F2F2F2") >= 3.0);
        assert!(contrast(&p.light.text, "#FFFFFF") >= 4.5);
    }

    #[test]
    fn hsv_round_trip() {
        for h in ["#FF0000", "#89CFF0", "#7A3CFF", "#000000", "#FFFFFF"] {
            let (hh, s, v) = hex_to_hsv(h);
            assert_eq!(hsv_to_hex(hh, s, v), h);
        }
    }
}
