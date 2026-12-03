//! Code shared by Spec64, ServiceScope, NLightin and their installer (Windows and Linux).

pub mod i18n;
pub mod look;
pub mod palette;
pub mod picker;
#[cfg(windows)]
pub mod services;
#[cfg(not(windows))]
#[path = "services_linux.rs"]
pub mod services;
pub mod settings;
#[cfg(windows)]
pub mod win;
/// The Linux counterparts of the Windows helpers the apps use (same names).
#[cfg(not(windows))]
#[path = "unix.rs"]
pub mod win;

use std::time::Duration;

/// True when the desktop turned animations off (GNOME "enable-animations"): every
/// animation is then instant.
#[cfg(not(windows))]
pub fn reduced_motion() -> bool {
    std::process::Command::new("gsettings")
        .args(["get", "org.gnome.desktop.interface", "enable-animations"])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim() == "false")
        .unwrap_or(false)
}

/// True when Windows "Animation effects" (SPI_GETCLIENTAREAANIMATION) is off:
/// every animation is then instant.
#[cfg(windows)]
pub fn reduced_motion() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::SystemParametersInfoW;
    let mut enabled: i32 = 1;
    let ok = unsafe { SystemParametersInfoW(0x1042, 0, &mut enabled as *mut i32 as _, 0) };
    ok != 0 && enabled == 0
}

/// Run `work` on a new thread, then `done(result)` on the UI thread.
pub fn spawn<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static, done: impl FnOnce(T) + Send + 'static) {
    std::thread::spawn(move || {
        let result = work();
        let _ = slint::invoke_from_event_loop(move || done(result));
    });
}

/// Run `f` on the UI thread after `ms` milliseconds.
pub fn after(ms: u64, f: impl FnOnce() + 'static) {
    slint::Timer::single_shot(Duration::from_millis(ms), f);
}

/// Save a picture of the window as PNG (developer screenshots: <APP>_SCREENSHOT=path).
pub fn snapshot(window: &slint::Window, path: &str) -> Result<(), String> {
    let buf = window.take_snapshot().map_err(|e| e.to_string())?;
    image::save_buffer(path, buf.as_bytes(), buf.width(), buf.height(), image::ExtendedColorType::Rgba8).map_err(|e| e.to_string())
}

/// Python's general float format ("{:g}"): 6 significant digits, no trailing zeros.
pub fn fmt_g(x: f64) -> String {
    if x == 0.0 {
        return "0".into();
    }
    let exp = x.abs().log10().floor() as i32;
    if !(-4..6).contains(&exp) {
        let s = format!("{:.5e}", x);
        let (m, e) = s.split_once('e').unwrap();
        let m = m.trim_end_matches('0').trim_end_matches('.');
        let e: i32 = e.parse().unwrap_or(0);
        return format!("{m}e{}{:02}", if e < 0 { '-' } else { '+' }, e.abs());
    }
    let decimals = (5 - exp).max(0) as usize;
    let s = format!("{:.*}", decimals, x);
    if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s }
}

/// 12345 -> "12 345" (Python's "{:,}" with the comma replaced by a space).
pub fn thousands(n: i64) -> String {
    let s = n.abs().to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(' ');
        }
        out.push(c);
    }
    if n < 0 { format!("-{out}") } else { out }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn general_format() {
        assert_eq!(fmt_g(1.0), "1");
        assert_eq!(fmt_g(2.5), "2.5");
        assert_eq!(fmt_g(100.0), "100");
        assert_eq!(fmt_g(0.1), "0.1");
        assert_eq!(fmt_g(1e9 / 1e9), "1");
        assert_eq!(fmt_g(2.5e9 / 1e9), "2.5");
        assert_eq!(fmt_g(866.7), "866.7");
    }

    #[test]
    fn groups() {
        assert_eq!(thousands(12345), "12 345");
        assert_eq!(thousands(999), "999");
        assert_eq!(thousands(1000000), "1 000 000");
    }
}
