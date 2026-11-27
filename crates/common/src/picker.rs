//! Accent colour picker logic (color_picker.py): a hue / saturation wheel, a brightness
//! strip, R / G / B and HEX fields, the scheme's blue and the Windows accent colour.
//! The Slint side (`AccentPicker` in ui/picker.slint) only reports gestures; this state
//! decides the colour and what every control shows.

use crate::palette::{self, BLUE, WINDOWS};

pub const WHEEL: f64 = 200.0; // wheel diameter, px
pub const MARK: f64 = 18.0; // marker diameter, px

#[derive(Clone, Debug)]
pub struct Picker {
    pub h: f64,
    pub s: f64,
    pub v: f64,
    pub windows: bool,
    pub win_color: Option<String>,
}

/// What the controls show.
#[derive(Clone, Debug, Default)]
pub struct PickerView {
    pub color: String,
    /// The hue at full brightness (the brightness strip's right end).
    pub full: String,
    pub hex: String,
    pub r: String,
    pub g: String,
    pub b: String,
    /// Marker position inside the wheel (top-left of the marker).
    pub mark_x: f64,
    pub mark_y: f64,
    pub dim: f64,
    pub bright: f64,
    pub windows: bool,
    pub has_windows: bool,
    pub win_color: String,
    pub blue_on: bool,
    /// The value to store: "#RRGGBB" or "windows".
    pub value: String,
}

fn hsv(hex: &str) -> (f64, f64, f64) {
    let (h, s, v) = palette::hex_to_hsv(hex);
    (h, s, v)
}

impl Picker {
    /// initial: "#RRGGBB" or "windows".
    pub fn new(initial: &str) -> Self {
        let win_color = palette::windows_accent();
        let windows = initial == WINDOWS && win_color.is_some();
        let start = if windows {
            win_color.clone().unwrap()
        } else {
            palette::valid_hex(initial).unwrap_or_else(|| BLUE.to_string())
        };
        let (h, s, v) = hsv(&start);
        Picker { h, s, v, windows, win_color }
    }

    pub fn color(&self) -> String {
        if self.windows
            && let Some(c) = &self.win_color {
                return c.clone();
            }
        palette::hsv_to_hex(self.h, self.s, self.v)
    }

    pub fn value(&self) -> String {
        if self.windows { WINDOWS.to_string() } else { self.color() }
    }

    /// A tap / drag on the wheel at (x, y) inside its box.
    pub fn pick_at(&mut self, x: f64, y: f64) {
        let r = WHEEL / 2.0;
        let (dx, dy) = (x - r, y - r);
        self.h = dy.atan2(dx).to_degrees().rem_euclid(360.0);
        self.s = (dx.hypot(dy) / r).min(1.0);
        if self.v < 0.05 {
            self.v = 1.0; // a black pick would hide the wheel choice
        }
        self.windows = false;
    }

    /// Brightness strip: 0..1.
    pub fn set_bright(&mut self, v: f64) {
        self.v = v.clamp(0.0, 1.0);
        self.windows = false;
    }

    pub fn set_color(&mut self, hex: &str) {
        let (h, s, v) = hsv(hex);
        self.h = h;
        self.s = s;
        self.v = v;
        self.windows = false;
    }

    /// R / G / B fields; false when one isn't a number (nothing changes).
    pub fn from_rgb(&mut self, r: &str, g: &str, b: &str) -> bool {
        let p = |s: &str| -> Option<f64> {
            let s = s.trim();
            if s.is_empty() { Some(0.0) } else { s.parse::<i64>().ok().map(|v| v.clamp(0, 255) as f64) }
        };
        match (p(r), p(g), p(b)) {
            (Some(r), Some(g), Some(b)) => {
                self.set_color(&palette::rgb_to_hex(r, g, b));
                true
            }
            _ => false,
        }
    }

    /// HEX field; false puts the current value back.
    pub fn from_hex(&mut self, text: &str) -> bool {
        match palette::valid_hex(text) {
            Some(c) => {
                self.set_color(&c);
                true
            }
            None => false,
        }
    }

    pub fn use_windows(&mut self) {
        if let Some(c) = self.win_color.clone() {
            let (h, s, v) = hsv(&c);
            self.h = h;
            self.s = s;
            self.v = v;
            self.windows = true;
        }
    }

    pub fn view(&self) -> PickerView {
        let c = self.color();
        let r = WHEEL / 2.0;
        let rad = self.s * r;
        let (cr, cg, cb) = palette::hex_to_rgb(&c);
        PickerView {
            full: palette::hsv_to_hex(self.h, self.s, 1.0),
            hex: c.clone(),
            r: cr.to_string(),
            g: cg.to_string(),
            b: cb.to_string(),
            mark_x: r + rad * self.h.to_radians().cos() - MARK / 2.0,
            mark_y: r + rad * self.h.to_radians().sin() - MARK / 2.0,
            dim: 1.0 - self.v,
            bright: (self.v * 100.0).round() / 100.0,
            windows: self.windows,
            has_windows: self.win_color.is_some(),
            win_color: self.win_color.clone().unwrap_or_else(|| "#000000".into()),
            blue_on: !self.windows && c == BLUE,
            value: self.value(),
            color: c,
        }
    }
}

/// Shared state of an open picker (None while no picker dialog is open).
pub type Shared = std::rc::Rc<std::cell::RefCell<Option<Picker>>>;

/// Repaints the open picker (what [`wire_picker!`] returns).
pub type Show = std::rc::Rc<dyn Fn(&Picker)>;

/// Run one gesture on the open picker, then repaint it.
pub fn handle(state: &Shared, show: &dyn Fn(&Picker), f: impl FnOnce(&mut Picker)) {
    let mut guard = state.borrow_mut();
    if let Some(p) = guard.as_mut() {
        f(p);
        show(p);
    }
}

/// Wire an app's `PickerBridge` global to a shared [`Picker`]. Returns the repaint
/// function (call it after opening a picker). Use inside the app crate:
/// `let show = scope_common::wire_picker!(app, PickerBridge, PickerView, state.clone());`
#[macro_export]
macro_rules! wire_picker {
    ($app:expr, $bridge:ty, $view:ident, $state:expr) => {{
        use slint::ComponentHandle as _;
        let state: $crate::picker::Shared = $state;
        let weak = $app.as_weak();
        let show: $crate::picker::Show = std::rc::Rc::new(move |p: &$crate::picker::Picker| {
            let Some(app) = weak.upgrade() else { return };
            let v = p.view();
            let col = |h: &str| $crate::palette::color(h);
            app.global::<$bridge>().set_view($view {
                color: col(&v.color),
                full: col(&v.full),
                hex: v.hex.into(),
                r: v.r.into(),
                g: v.g.into(),
                b: v.b.into(),
                mark_x: v.mark_x as f32,
                mark_y: v.mark_y as f32,
                dim: v.dim as f32,
                bright: v.bright as f32,
                windows: v.windows,
                has_windows: v.has_windows,
                win_color: col(&v.win_color),
                blue_on: v.blue_on,
            });
        });
        let bridge = $app.global::<$bridge>();
        {
            let (s, sh) = (state.clone(), show.clone());
            bridge.on_pick_at(move |x, y| $crate::picker::handle(&s, &*sh, |p| p.pick_at(x as f64, y as f64)));
        }
        {
            let (s, sh) = (state.clone(), show.clone());
            bridge.on_bright(move |v| $crate::picker::handle(&s, &*sh, |p| p.set_bright(v as f64)));
        }
        {
            let (s, sh) = (state.clone(), show.clone());
            bridge.on_rgb(move |r, g, b| $crate::picker::handle(&s, &*sh, |p| {
                p.from_rgb(&r, &g, &b);
            }));
        }
        {
            let (s, sh) = (state.clone(), show.clone());
            bridge.on_hex(move |h| $crate::picker::handle(&s, &*sh, |p| {
                p.from_hex(&h);
            }));
        }
        {
            let (s, sh) = (state.clone(), show.clone());
            bridge.on_blue(move || $crate::picker::handle(&s, &*sh, |p| p.set_color($crate::palette::BLUE)));
        }
        {
            let (s, sh) = (state.clone(), show.clone());
            bridge.on_windows(move || $crate::picker::handle(&s, &*sh, |p| p.use_windows()));
        }
        show
    }};
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wheel_centre_is_white_at_full_brightness() {
        let mut p = Picker { h: 0.0, s: 1.0, v: 1.0, windows: false, win_color: None };
        p.pick_at(100.0, 100.0);
        assert_eq!(p.color(), "#FFFFFF");
        p.pick_at(200.0, 100.0); // 3 o'clock: red
        assert_eq!(p.color(), "#FF0000");
    }

    #[test]
    fn black_pick_lifts_brightness() {
        let mut p = Picker { h: 0.0, s: 0.0, v: 0.0, windows: false, win_color: None };
        p.pick_at(150.0, 100.0);
        assert_eq!(p.v, 1.0);
    }

    #[test]
    fn bad_fields_change_nothing() {
        let mut p = Picker { h: 10.0, s: 0.5, v: 0.5, windows: false, win_color: None };
        let before = p.color();
        assert!(!p.from_rgb("x", "1", "2"));
        assert!(!p.from_hex("nothex"));
        assert_eq!(p.color(), before);
        assert!(p.from_rgb("300", "", "0"));
        assert_eq!(p.color(), "#FF0000");
    }
}
