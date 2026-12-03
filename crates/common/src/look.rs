//! The design system of the platform: Material 3 Expressive on Linux, Fluent 2 on Windows
//! (the same as Mirage). Both are built from one accent colour, by default the system's:
//! the GTK theme's accent on Linux, the Windows accent colour on Windows.
//!
//! Material: an M3 scheme from the accent (tonal palettes in OKLCH, tone t mapped to
//! OKLab lightness (t + 16) / 116, as Mirage's pages do). Fluent: Windows 11 neutrals
//! (Mica base, layers, strokes) with the accent shaded as Windows shades it.

/// True for the Fluent look: on Windows, or anywhere with SCOPE_LOOK=fluent (and
/// SCOPE_LOOK=material gives Material on Windows); a developer switch for screenshots.
pub fn is_fluent() -> bool {
    match std::env::var("SCOPE_LOOK").as_deref() {
        Ok("fluent") => true,
        Ok("material") => false,
        _ => cfg!(windows),
    }
}

/// Colour roles of one theme of the look (all "#RRGGBB").
#[derive(Clone, Debug, PartialEq)]
pub struct Roles {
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
    pub accent_container: String,
    pub on_accent_container: String,
    pub selected: String,
    pub on_selected: String,
    pub surface_high: String,
    pub stroke: String,
    pub toast: String,
    pub on_toast: String,
    pub red: String,
}

// ---------------------------------------------------------------------------
//  OKLCH
// ---------------------------------------------------------------------------

fn lin(c: f64) -> f64 {
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

fn gam(c: f64) -> f64 {
    if c <= 0.0031308 { 12.92 * c } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 }
}

/// (L, C, h in radians) of a "#rrggbb" colour.
pub fn to_oklch(hex: &str) -> (f64, f64, f64) {
    let (r, g, b) = crate::palette::hex_to_rgb(hex);
    let (r, g, b) = (lin(r as f64 / 255.0), lin(g as f64 / 255.0), lin(b as f64 / 255.0));
    let l = (0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b).cbrt();
    let m = (0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b).cbrt();
    let s = (0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b).cbrt();
    let ll = 0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s;
    let a = 1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s;
    let bb = 0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s;
    (ll, a.hypot(bb), bb.atan2(a))
}

fn oklch_rgb(l: f64, c: f64, h: f64) -> [f64; 3] {
    let (a, b) = (c * h.cos(), c * h.sin());
    let l_ = (l + 0.3963377774 * a + 0.2158037573 * b).powi(3);
    let m_ = (l - 0.1055613458 * a - 0.0638541728 * b).powi(3);
    let s_ = (l - 0.0894841775 * a - 1.291485548 * b).powi(3);
    [
        4.0767416621 * l_ - 3.3077115913 * m_ + 0.2309699292 * s_,
        -1.2684380046 * l_ + 2.6097574011 * m_ - 0.3413193965 * s_,
        -0.0041960863 * l_ - 0.7034186147 * m_ + 1.707614701 * s_,
    ]
}

/// The colour of tone t (0-100) at this chroma and hue; chroma drops until it fits sRGB.
pub fn tone(t: f64, chroma: f64, hue: f64) -> String {
    let l = ((t + 16.0) / 116.0).min(1.0);
    let mut c = chroma;
    let rgb = loop {
        let rgb = oklch_rgb(l, c, hue);
        if rgb.iter().all(|v| (-0.0005..=1.0005).contains(v)) || c < 0.001 {
            break rgb;
        }
        c *= 0.92;
    };
    let ch = |v: f64| (gam(v.clamp(0.0, 1.0)) * 255.0).round();
    crate::palette::rgb_to_hex(ch(rgb[0]), ch(rgb[1]), ch(rgb[2]))
}

// ---------------------------------------------------------------------------
//  The two looks
// ---------------------------------------------------------------------------

/// Material 3 roles from a seed colour. `mono`: no chroma at all, black / white primary.
pub fn material(seed: &str, dark: bool, mono: bool) -> Roles {
    let (_, c, h) = to_oklch(seed);
    let k = if mono { 0.0 } else { 1.0 };
    let p = |t: f64| tone(t, c.max(0.09) * k, h);
    let s = |t: f64| tone(t, 0.035 * k, h);
    let n = |t: f64| tone(t, 0.008 * k, h);
    let v = |t: f64| tone(t, 0.02 * k, h);
    let d = |light: f64, dark_t: f64| if dark { dark_t } else { light };
    let primary = if mono { n(d(10.0, 95.0)) } else { p(d(40.0, 80.0)) };
    Roles {
        bg: n(d(98.0, 6.0)),
        card: n(d(96.0, 10.0)),
        hover: n(d(94.0, 12.0)),
        fill: n(d(90.0, 22.0)),
        divider: v(d(80.0, 30.0)),
        text: n(d(10.0, 90.0)),
        secondary: v(d(30.0, 80.0)),
        tertiary: v(d(50.0, 60.0)),
        on_accent: if mono { n(d(98.0, 10.0)) } else { p(d(100.0, 20.0)) },
        accent_text: primary.clone(),
        accent: primary,
        accent_container: p(d(90.0, 30.0)),
        on_accent_container: p(d(10.0, 90.0)),
        selected: s(d(90.0, 30.0)),
        on_selected: s(d(10.0, 90.0)),
        surface_high: n(d(92.0, 17.0)),
        stroke: v(d(50.0, 60.0)),
        toast: n(d(20.0, 90.0)),
        on_toast: n(d(95.0, 20.0)),
        red: if dark { "#FFB4AB".into() } else { "#BA1A1A".into() },
    }
}

/// Fluent 2 (Windows 11) roles with the accent shaded like the system does.
pub fn fluent(seed: &str, dark: bool, mono: bool) -> Roles {
    let (_, c, h) = to_oklch(seed);
    let a = |t: f64| tone(t, if mono { 0.0 } else { c }, h);
    let s = |light: &str, dark_v: &str| -> String { if dark { dark_v.into() } else { light.into() } };
    let accent = if mono { s("#1A1A1A", "#FFFFFF") } else { a(if dark { 80.0 } else { 42.0 }) };
    let accent_text = if mono { accent.clone() } else { a(if dark { 88.0 } else { 30.0 }) };
    Roles {
        bg: s("#F3F3F3", "#202020"),
        card: s("#F9F9F9", "#2B2B2B"),
        hover: s("#F0F0F0", "#323232"),
        fill: s("#FFFFFF", "#383838"),
        divider: s("#E5E5E5", "#3B3B3B"),
        text: s("#1A1A1A", "#FFFFFF"),
        secondary: s("#5D5D5D", "#C5C5C5"),
        tertiary: s("#8A8A8A", "#9A9A9A"),
        on_accent: s("#FFFFFF", "#000000"),
        accent_container: crate::palette::mix_pub(&accent, &s("#F9F9F9", "#2B2B2B"), 0.82),
        on_accent_container: accent_text.clone(),
        accent,
        accent_text,
        selected: s("#EAEAEA", "#373737"),
        on_selected: s("#1A1A1A", "#FFFFFF"),
        surface_high: s("#FFFFFF", "#2C2C2C"),
        stroke: s("#C9C9C9", "#4A4A4A"),
        toast: s("#2B2B2B", "#F3F3F3"),
        on_toast: s("#FFFFFF", "#1A1A1A"),
        red: s("#C42B1C", "#FF99A4"),
    }
}

/// The platform's look.
pub fn roles(seed: &str, dark: bool, mono: bool) -> Roles {
    if is_fluent() { fluent(seed, dark, mono) } else { material(seed, dark, mono) }
}

// ---------------------------------------------------------------------------
//  The system accent
// ---------------------------------------------------------------------------

/// The system accent colour: Windows' accent, or the GTK theme's on Linux.
pub fn system_accent() -> Option<String> {
    #[cfg(windows)]
    return crate::palette::windows_accent();
    #[cfg(not(windows))]
    return gtk_accent();
}

/// GTK themes that follow libadwaita define @accent_bg_color; older ones only
/// @theme_selected_bg_color. Read from the user's GTK 3 / GTK 4 CSS (with @imports), which
/// is where desktop shells (and wallpaper-colour tools) put the accent.
#[cfg(not(windows))]
pub fn gtk_accent() -> Option<String> {
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(std::path::PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".config")))?;
    for file in ["gtk-3.0/gtk.css", "gtk-4.0/gtk.css"] {
        let mut seen = Vec::new();
        if let Some(c) = css_accent(&config.join(file), &mut seen) {
            return Some(c);
        }
    }
    None
}

/// The accent defined in a CSS file or in what it @imports (depth-first, at most 16 files).
#[cfg(not(windows))]
fn css_accent(path: &std::path::Path, seen: &mut Vec<std::path::PathBuf>) -> Option<String> {
    if seen.len() > 16 || seen.iter().any(|p| p == path) {
        return None;
    }
    seen.push(path.to_path_buf());
    let text = std::fs::read_to_string(path).ok()?;
    let mut fallback = None;
    for line in text.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("@define-color") {
            let mut it = rest.split_whitespace();
            let (Some(name), Some(value)) = (it.next(), it.next()) else { continue };
            let value = crate::palette::valid_hex(value.trim_end_matches(';'));
            match name {
                "accent_bg_color" => {
                    if value.is_some() {
                        return value;
                    }
                }
                "theme_selected_bg_color" if fallback.is_none() => fallback = value,
                _ => {}
            }
        } else if let Some(rest) = line.strip_prefix("--accent-bg-color:") {
            if let Some(v) = crate::palette::valid_hex(rest.trim().trim_end_matches(';')) {
                return Some(v);
            }
        } else if let Some(rest) = line.strip_prefix("@import") {
            let target = rest.trim().trim_start_matches("url(").trim_end_matches(';').trim_end_matches(')');
            let target = target.trim_matches(|c| c == '"' || c == '\'');
            if target.contains("://") || target.is_empty() {
                continue;
            }
            let next = path.parent().map(|d| d.join(target)).unwrap_or_else(|| target.into());
            if let Some(c) = css_accent(&next, seen) {
                return Some(c);
            }
        }
    }
    fallback
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palette::contrast;

    #[test]
    fn tones_get_lighter() {
        let (_, c, h) = to_oklch("#3B5BA9");
        let l = |t| crate::palette::hex_to_rgb(&tone(t, c, h)).1;
        assert!(l(10.0) < l(40.0) && l(40.0) < l(90.0));
    }

    #[test]
    fn both_looks_are_readable() {
        for seed in ["#4CC2FF", "#F1BE6D", "#7A3CFF", "#0E8A4C"] {
            for dark in [false, true] {
                for r in [material(seed, dark, false), fluent(seed, dark, false), material(seed, dark, true)] {
                    assert!(contrast(&r.text, &r.bg) >= 7.0, "{seed} {dark} {r:?}");
                    assert!(contrast(&r.on_accent, &r.accent) >= 3.0, "{seed} {dark} {r:?}");
                    assert!(contrast(&r.secondary, &r.card) >= 4.5, "{seed} {dark} {r:?}");
                }
            }
        }
    }

    #[cfg(not(windows))]
    #[test]
    fn gtk_css_accent_follows_imports() {
        let dir = std::env::temp_dir().join(format!("look-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("gtk.css"), "/* x */\n@import url(\"theme.css\");\n").unwrap();
        std::fs::write(dir.join("theme.css"), "@define-color theme_selected_bg_color #112233;\n@define-color accent_bg_color #f1be6d;\n").unwrap();
        let mut seen = Vec::new();
        assert_eq!(css_accent(&dir.join("gtk.css"), &mut seen).as_deref(), Some("#F1BE6D"));
        std::fs::remove_dir_all(&dir).ok();
    }
}
