//! ServiceScope — viewer and manager for Windows services (service_scope.py).
//!
//! Lists services with their account, start type, PID and program file; filters them by
//! status and privilege (System / service accounts / user) and shows the whole machine
//! as a storage-style privilege bar. A service opens in a bottom sheet with one-click
//! actions, each confirmed first: stop, delete the service (its registry key is backed
//! up), delete its file (to the Recycle Bin, never a Windows system file), or both.
//! The toolbar can also send any picked file to the Recycle Bin.
//!
//! All state lives here; ui/app.slint only draws it (through the `Ui` global) and
//! reports gestures back. Service control runs on worker threads.
//!
//! `ServiceScope.exe --reset` shows the first-run setup again. Developer switches:
//! SERVICESCOPE_SETTINGS=path, SERVICESCOPE_SELFTEST=1 (walks every sheet and dialog),
//! SERVICESCOPE_SELFTEST_EXIT=1, SERVICESCOPE_SCREENSHOT=path.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use serde_json::{Map, Value};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use scope_common::palette::{self, Neutrals};
use scope_common::services::{self, Service};
use scope_common::{i18n, settings as cfg, win};

slint::include_modules!();

const APP_NAME: &str = "ServiceScope";
const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
const THEMES: [&str; 3] = ["system", "dark", "light"];
const ACCENTS: [&str; 2] = ["color", "mono"];
const LANGS: [&str; 6] = ["auto", "ru", "uk", "es", "zh", "en"];
/// Search is applied this long after the last keystroke (hundreds of rows).
const SEARCH_DEBOUNCE_MS: u64 = 180;

/// The shared controls (picker, dialogs) ask for English text; ServiceScope's tables
/// are keyed by id, so those phrases are added to every table under their English text.
const ALIASES: [(&str, &str); 6] = [
    ("Accent colour", "accent"),
    ("Blue", "cp_blue"),
    ("Brightness", "cp_brightness"),
    ("Follow the Windows accent colour", "cp_follow_windows"),
    ("Windows accent", "accent_windows"),
    ("Close", "ok"),
];

/// `t("key")` / `t("key", name = value)`: the string with this id.
macro_rules! t {
    ($key:expr) => { i18n::tr($key) };
    ($key:expr, $($name:ident = $value:expr),+ $(,)?) => {
        i18n::trf($key, &[$((stringify!($name), ($value).to_string())),+])
    };
}

// ---------------------------------------------------------------------------
//  Settings (%LOCALAPPDATA%\ServiceScope\settings.json)
// ---------------------------------------------------------------------------
#[derive(Clone, Debug, serde::Serialize)]
struct Settings {
    oobe_done: bool,
    /// light | dark | system
    mode: String,
    /// auto | ru | uk | es | zh | en
    language: String,
    /// success toasts (errors always show)
    notifications: bool,
    /// color (blue / own colour) | mono (black / white)
    accent: String,
    /// "" (blue #4CC2FF) | "#RRGGBB" | "windows"
    accent_color: String,
}

fn load_settings(path: &std::path::Path) -> (Settings, Option<cfg::Issue>) {
    let (m, issue) = cfg::read(path, false);
    let s = Settings {
        oobe_done: cfg::take(&m, "oobe_done", false),
        mode: cfg::take(&m, "mode", "system".into()),
        language: cfg::take(&m, "language", "auto".into()),
        notifications: cfg::take(&m, "notifications", true),
        accent: cfg::take(&m, "accent", "color".into()),
        accent_color: cfg::take(&m, "accent_color", String::new()),
    };
    (s, issue)
}

// ---------------------------------------------------------------------------
//  System info
// ---------------------------------------------------------------------------
fn account_name() -> String {
    std::env::var(if cfg!(windows) { "USERNAME" } else { "USER" }).ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "User".into())
}

/// The full name from the GECOS field of /etc/passwd; falls back to the account name.
#[cfg(not(windows))]
fn display_name() -> String {
    let account = account_name();
    std::fs::read_to_string("/etc/passwd")
        .unwrap_or_default()
        .lines()
        .find_map(|l| {
            let f: Vec<&str> = l.split(':').collect();
            (f.first() == Some(&account.as_str())).then(|| f.get(4).map(|g| g.split(',').next().unwrap_or("").trim().to_string()))?
        })
        .filter(|n| !n.is_empty())
        .unwrap_or(account)
}

/// "myhost · CachyOS Linux".
#[cfg(not(windows))]
fn machine() -> String {
    let name = std::fs::read_to_string("/proc/sys/kernel/hostname")
        .or_else(|_| std::fs::read_to_string("/etc/hostname"))
        .map(|s| s.trim().to_string())
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "This PC".into());
    let os = std::fs::read_to_string("/etc/os-release")
        .unwrap_or_default()
        .lines()
        .find_map(|l| l.strip_prefix("PRETTY_NAME=").map(|v| v.trim_matches('"').to_string()))
        .unwrap_or_else(|| "Linux".into());
    format!("{name} · {os}")
}

/// Windows display name ("Full name"); falls back to the account name.
#[cfg(windows)]
fn display_name() -> String {
    use windows_sys::Win32::NetworkManagement::NetManagement::{NetApiBufferFree, NetUserGetInfo, USER_INFO_10};
    use windows_sys::Win32::Security::Authentication::Identity::{GetUserNameExW, NameDisplay};
    let account = account_name();
    // Domain / Microsoft accounts
    unsafe {
        let mut size: u32 = 256;
        let mut buf = vec![0u16; size as usize];
        if GetUserNameExW(NameDisplay, buf.as_mut_ptr(), &mut size) {
            let name = win::from_wide(&buf[..size as usize]).trim().to_string();
            if !name.is_empty() {
                return name;
            }
        }
    }
    // Local accounts: USER_INFO_10.usri10_full_name
    unsafe {
        let mut ptr: *mut u8 = std::ptr::null_mut();
        let user = win::wide(&account);
        if NetUserGetInfo(std::ptr::null(), user.as_ptr(), 10, &mut ptr) == 0 && !ptr.is_null() {
            let info = &*(ptr as *const USER_INFO_10);
            let full = if info.usri10_full_name.is_null() { String::new() } else { win::from_wide_ptr(info.usri10_full_name).trim().to_string() };
            NetApiBufferFree(ptr as _);
            if !full.is_empty() {
                return full;
            }
        }
    }
    account
}

/// "DESKTOP-1 · Windows 11".
#[cfg(windows)]
fn machine() -> String {
    use winreg::enums::HKEY_LOCAL_MACHINE;
    let name = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "This PC".into());
    let build: u32 = winreg::RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion")
        .and_then(|k| k.get_value::<String, _>("CurrentBuildNumber"))
        .ok()
        .and_then(|b| b.parse().ok())
        .unwrap_or(0);
    let release = if build >= 22000 { "11" } else { "10" };
    format!("{name} · Windows {release}")
}

// ---------------------------------------------------------------------------
//  State
// ---------------------------------------------------------------------------
/// One step of a service action (run off the UI thread).
#[derive(Clone)]
enum Step {
    Stop(String),
    Backup(String),
    Delete(String),
    DeleteFile(String),
}

fn run_step(step: &Step) -> (bool, String) {
    match step {
        Step::Stop(name) => services::stop_service(name, Duration::from_secs(20)),
        Step::Backup(name) => services::backup_service(name, APP_NAME),
        Step::Delete(name) => services::run_sc(&["delete", name]),
        Step::DeleteFile(path) => services::delete_file(path),
    }
}

/// A button of the service sheet.
#[derive(Clone, Copy)]
enum Act {
    Stop,
    Open,
    DeleteService,
    DeleteFile,
    DeleteBoth,
}

type Action = Box<dyn FnOnce(&Ctx)>;

struct State {
    settings: Settings,
    settings_path: PathBuf,
    admin: bool,
    display_name: String,
    machine: String,
    system_lang: String,
    // ---- data
    services: Vec<Service>,
    loaded: bool,
    busy: bool,
    // ---- view
    oobe_step: i32,
    query: String,
    status: String,
    account: String,
    list_open: bool,
    /// Indices into `services` of the rows shown.
    shown: Vec<usize>,
    search_gen: u64,
    // ---- popups
    sheet_svc: Option<Service>,
    sheet_acts: Vec<Act>,
    sheet_gen: u64,
    confirm: Option<Action>,
    toast_gen: u64,
    picker: scope_common::picker::Shared,
    picker_show: Option<scope_common::picker::Show>,
    /// The theme follows Windows: its last known darkness.
    system_dark: bool,
}

#[derive(Clone)]
struct Ctx {
    st: Rc<RefCell<State>>,
    app: slint::Weak<AppWindow>,
}

thread_local! {
    static CTX: RefCell<Option<Ctx>> = const { RefCell::new(None) };
}

fn with_ctx(f: impl FnOnce(&Ctx)) {
    let ctx = CTX.with(|c| c.borrow().clone());
    if let Some(ctx) = ctx {
        f(&ctx);
    }
}

/// `job` on a worker thread, then `done(ctx, result)` on the UI thread.
fn work<T: Send + 'static>(job: impl FnOnce() -> T + Send + 'static, done: impl FnOnce(&Ctx, T) + Send + 'static) {
    scope_common::spawn(job, move |r| with_ctx(|c| done(c, r)));
}

fn ss(s: impl AsRef<str>) -> SharedString {
    SharedString::from(s.as_ref())
}

fn model<T: Clone + 'static>(v: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(v))
}

/// The string with id `key`, or None when no table has it.
fn t_opt(key: &str) -> Option<String> {
    let s = i18n::tr(key);
    (s != key).then_some(s)
}

fn status_label(status: &str) -> String {
    t_opt(&format!("st_{status}")).unwrap_or_else(|| t!("st_unknown"))
}

fn start_label(start: &str) -> String {
    t_opt(&format!("start_{start}")).unwrap_or_else(|| {
        let mut c = start.chars();
        c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
    })
}

fn account_label(label: &str) -> String {
    t_opt(&format!("acc_{label}")).unwrap_or_else(|| label.to_string())
}

fn tier_of(key: &str) -> i32 {
    match key {
        "system" => 3,
        "service" => 2,
        "user" => 1,
        _ => 0,
    }
}

/// Does the service pass the search and the two filters?
fn matches(s: &Service, query: &str, status: &str, account: &str) -> bool {
    let q = query.trim().to_lowercase();
    if !q.is_empty() && ![&s.name, &s.display, &s.account].iter().any(|f| f.to_lowercase().contains(&q)) {
        return false;
    }
    match status {
        "running" if s.status != "running" => return false,
        "stopped" if s.status == "running" => return false,
        _ => {}
    }
    let tier = tier_of(account);
    tier == 0 || s.risk == tier
}

impl Ctx {
    fn app(&self) -> AppWindow {
        self.app.upgrade().expect("window is gone")
    }

    fn save_settings(&self) {
        let st = self.st.borrow();
        let value = serde_json::to_value(&st.settings).unwrap_or_default();
        cfg::save(&st.settings_path, &value);
    }

    // ---- theme + language -------------------------------------------------
    fn apply_theme(&self) {
        let (accent, accent_color, mode) = {
            let st = self.st.borrow();
            (st.settings.accent.clone(), st.settings.accent_color.clone(), st.settings.mode.clone())
        };
        let pal = palette::palette_for(&accent, &accent_color, Neutrals::Service);
        self.st.borrow_mut().system_dark = palette::system_dark();
        let colors = palette::theme_colors(&pal, Neutrals::Service, palette::mode_is_dark(&mode));
        let app = self.app();
        scope_common::apply_theme_colors!(app.global::<Theme>(), &colors);
    }

    fn set_mode(&self, mode: &str) {
        self.st.borrow_mut().settings.mode = mode.into();
        self.save_settings();
        self.apply_theme();
        self.render_settings();
    }

    fn set_accent(&self, accent: &str) {
        self.st.borrow_mut().settings.accent = accent.into();
        self.save_settings();
        self.apply_theme();
        self.render_settings();
    }

    /// value: "" (blue) | "#RRGGBB" | "windows".
    fn set_accent_color(&self, value: &str) {
        self.st.borrow_mut().settings.accent_color = value.into();
        self.set_accent("color");
    }

    fn set_language(&self, code: &str) {
        self.st.borrow_mut().settings.language = code.into();
        self.save_settings();
        let lang = i18n::set_language(code, &self.st.borrow().system_lang);
        self.app().global::<T>().set_lang(ss(lang));
        self.render_all();
    }

    fn set_notifications(&self, on: bool) {
        self.st.borrow_mut().settings.notifications = on;
        self.save_settings();
        self.render_settings();
    }

    // ---- toast ------------------------------------------------------------
    /// Errors always show; successes only with notifications on.
    fn toast(&self, msg: &str, ok: bool) {
        if ok && !self.st.borrow().settings.notifications {
            return;
        }
        let generation = {
            let mut st = self.st.borrow_mut();
            st.toast_gen += 1;
            st.toast_gen
        };
        let app = self.app();
        let ui = app.global::<Ui>();
        ui.set_toast_text(ss(msg));
        ui.set_toast_ok(ok);
        ui.set_toast_shown(true);
        let me = self.clone();
        scope_common::after(if ok { 3500 } else { 7000 }, move || {
            if me.st.borrow().toast_gen == generation {
                me.app().global::<Ui>().set_toast_shown(false);
            }
        });
    }

    // ---- confirm ------------------------------------------------------------
    fn confirm(&self, title: &str, message: &str, yes: &str, danger: bool, on_yes: Action) {
        self.st.borrow_mut().confirm = Some(on_yes);
        let app = self.app();
        let ui = app.global::<Ui>();
        ui.set_confirm_title(ss(title));
        ui.set_confirm_text(ss(message));
        ui.set_confirm_yes_text(ss(yes));
        ui.set_confirm_danger(danger);
        ui.set_confirm_open(true);
    }

    fn confirm_close(&self, yes: bool) {
        let action = self.st.borrow_mut().confirm.take();
        self.app().global::<Ui>().set_confirm_open(false);
        self.app().invoke_focus_keys();
        if let (true, Some(action)) = (yes, action) {
            action(self);
        }
    }

    // ---- bottom sheets ------------------------------------------------------
    fn show_sheet(&self, name: &str) {
        let generation = {
            let mut st = self.st.borrow_mut();
            st.sheet_gen += 1;
            st.sheet_gen
        };
        let app = self.app();
        let ui = app.global::<Ui>();
        ui.set_sheet_up(false);
        ui.set_sheet(ss(name));
        // one frame later, so the card slides up
        let me = self.clone();
        scope_common::after(16, move || {
            if me.st.borrow().sheet_gen == generation {
                me.app().global::<Ui>().set_sheet_up(true);
            }
        });
    }

    fn close_sheet(&self) {
        let app = self.app();
        let ui = app.global::<Ui>();
        if ui.get_sheet().is_empty() {
            return;
        }
        let generation = {
            let mut st = self.st.borrow_mut();
            st.sheet_gen += 1;
            st.sheet_svc = None;
            st.sheet_gen
        };
        ui.set_sheet_up(false);
        let me = self.clone();
        let delay = if scope_common::reduced_motion() { 0 } else { 330 };
        scope_common::after(delay, move || {
            if me.st.borrow().sheet_gen == generation {
                me.app().global::<Ui>().set_sheet(SharedString::new());
            }
        });
        app.invoke_focus_keys();
    }

    fn open_service(&self, s: Service) {
        let exe = services::exe_from_binpath(&s.binpath);
        let mut acts: Vec<(String, Act, i32)> = Vec::new(); // text, act, tone (0 accent, 1 red)
        if s.status == "running" {
            acts.push((t!("btn_stop"), Act::Stop, 0));
        }
        if !exe.is_empty() {
            acts.push((t!("btn_open_location"), Act::Open, 0));
        }
        acts.push((t!("btn_del_service"), Act::DeleteService, 1));
        if !exe.is_empty() && !services::protected_file(&exe) {
            // never svchost.exe & co.
            acts.push((t!("btn_del_file"), Act::DeleteFile, 1));
            acts.push((t!("btn_del_both"), Act::DeleteBoth, 1));
        }
        let dash = |v: &str| if v.is_empty() { "—".to_string() } else { v.to_string() };
        let info = vec![
            (t!("f_status"), status_label(&s.status), false),
            (t!("f_startup"), start_label(&s.start), false),
            (t!("f_runs_as"), s.account.clone(), false),
            (t!("f_privilege"), account_label(&s.sec_label), false),
            (t!("f_pid"), if s.pid != 0 { s.pid.to_string() } else { "—".into() }, false),
            (t!("f_file"), dash(&exe), !exe.is_empty()),
        ];
        let app = self.app();
        let ui = app.global::<Ui>();
        ui.set_sheet_title(ss(&s.display));
        ui.set_sheet_sub(ss(&s.name));
        ui.set_sheet_risk(s.risk);
        ui.set_info(model(info.into_iter().map(|(key, value, mono)| InfoRow { key: ss(key), value: ss(value), mono }).collect()));
        ui.set_buttons(model(acts.iter().map(|(text, _, tone)| SheetBtn { text: ss(text), tone: *tone }).collect()));
        {
            let mut st = self.st.borrow_mut();
            st.sheet_acts = acts.into_iter().map(|a| a.1).collect();
            st.sheet_svc = Some(s);
        }
        self.show_sheet("service");
    }

    fn sheet_button(&self, i: usize) {
        let (act, s) = {
            let st = self.st.borrow();
            (st.sheet_acts.get(i).copied(), st.sheet_svc.clone())
        };
        let (Some(act), Some(s)) = (act, s) else { return };
        self.close_sheet();
        match act {
            Act::Stop => self.do_stop(&s),
            Act::Open => self.do_open_location(&s),
            Act::DeleteService => self.do_delete_service(&s),
            Act::DeleteFile => self.do_delete_file(&s),
            Act::DeleteBoth => self.do_delete_both(&s),
        }
    }

    fn open_settings(&self) {
        self.render_settings_now();
        self.show_sheet("settings");
    }

    fn open_about(&self) {
        let (machine, lang, user, admin) = {
            let st = self.st.borrow();
            (st.machine.clone(), st.system_lang.clone(), st.display_name.clone(), st.admin)
        };
        let info = vec![
            ("Rust".to_string(), "Slint 1.19".to_string()),
            (t!("a_computer"), machine),
            (t!("a_language"), lang),
            (t!("a_user"), user),
            (t!("a_admin"), if admin { t!("yes") } else { t!("no") }),
            (t!("a_shortcuts"), "Ctrl+F · F5 · Esc".to_string()),
        ];
        let app = self.app();
        let ui = app.global::<Ui>();
        ui.set_sheet_sub(ss(t!("version", v = APP_VERSION)));
        ui.set_info(model(info.into_iter().map(|(key, value)| InfoRow { key: ss(key), value: ss(value), mono: false }).collect()));
        self.show_sheet("about");
    }

    fn render_settings(&self) {
        self.render_settings_now();
    }

    fn render_settings_now(&self) {
        let st = self.st.borrow();
        let s = &st.settings;
        let app = self.app();
        let ui = app.global::<Ui>();
        ui.set_set_mode(THEMES.iter().position(|m| *m == s.mode).unwrap_or(0) as i32);
        ui.set_set_accent(ACCENTS.iter().position(|a| *a == s.accent).unwrap_or(0) as i32);
        ui.set_set_color(s.accent == "color");
        let swatch = palette::accent_source(&s.accent_color).unwrap_or_else(|| palette::BLUE.to_string());
        ui.set_set_swatch(palette::color(&swatch));
        ui.set_set_can_reset(!s.accent_color.is_empty());
        ui.set_set_lang(LANGS.iter().position(|l| *l == s.language).unwrap_or(0) as i32);
        ui.set_set_notif(s.notifications);
    }

    fn open_color_picker(&self) {
        let current = {
            let st = self.st.borrow();
            if st.settings.accent_color.is_empty() { palette::BLUE.to_string() } else { st.settings.accent_color.clone() }
        };
        let picker = scope_common::picker::Picker::new(&current);
        let show = self.st.borrow().picker_show.clone();
        if let Some(show) = show {
            show(&picker);
        }
        *self.st.borrow().picker.borrow_mut() = Some(picker);
        self.app().global::<Ui>().set_picker_open(true);
    }

    fn picker_close(&self, apply: bool) {
        let value = self.st.borrow().picker.borrow_mut().take().map(|p| p.value());
        self.app().global::<Ui>().set_picker_open(false);
        if let (true, Some(v)) = (apply, value) {
            self.set_accent_color(&v);
        }
    }

    // ---- data -----------------------------------------------------------------
    fn set_busy(&self, busy: bool) {
        self.st.borrow_mut().busy = busy;
        self.app().global::<Ui>().set_busy(busy);
    }

    fn reload(&self) {
        if self.st.borrow().busy {
            return;
        }
        self.set_busy(true);
        work(
            || std::panic::catch_unwind(services::load_services).map_err(|_| "the service list could not be read".to_string()),
            |c, result| {
                c.set_busy(false);
                match result {
                    Ok(list) => c.st.borrow_mut().services = list,
                    Err(e) => c.toast(&e, false), // keep the last list
                }
                c.st.borrow_mut().loaded = true;
                c.render_list();
            },
        );
    }

    /// Run `steps` off the UI thread (the first failure ends the chain), then report
    /// with `report(results)` and reload the list.
    fn run_steps(&self, steps: Vec<Step>, report: impl FnOnce(&Ctx, Vec<(bool, String)>) + Send + 'static) {
        self.set_busy(true);
        work(
            move || {
                let mut results = Vec::new();
                for step in &steps {
                    let r = run_step(step);
                    let failed = !r.0;
                    results.push(r);
                    if failed {
                        break;
                    }
                }
                results
            },
            move |c, results| {
                c.set_busy(false);
                report(c, results);
                c.reload();
            },
        );
    }

    fn do_stop(&self, s: &Service) {
        let name = s.name.clone();
        self.confirm(
            &t!("q_stop_title"),
            &t!("q_stop_body", name = s.display),
            &t!("stop"),
            false,
            Box::new(move |c: &Ctx| {
                c.run_steps(vec![Step::Stop(name.clone())], move |c, r| {
                    let (ok, out) = r.last().cloned().unwrap_or((true, String::new()));
                    c.toast(&if ok { t!("t_stopped", name = name) } else { t!("t_stop_failed", err = out) }, ok);
                });
            }),
        );
    }

    fn do_delete_service(&self, s: &Service) {
        let name = s.name.clone();
        self.confirm(
            &t!("q_del_service_title"),
            &t!("q_del_service_body", name = s.display),
            &t!("delete"),
            true,
            Box::new(move |c: &Ctx| {
                let steps = vec![Step::Stop(name.clone()), Step::Backup(name.clone()), Step::Delete(name.clone())];
                c.run_steps(steps, move |c, r| {
                    let ok = r.len() == 3 && r.iter().all(|x| x.0);
                    let out = r.last().map(|x| x.1.clone()).unwrap_or_default();
                    c.toast(&if ok { t!("t_service_deleted", name = name) } else { t!("t_delete_failed", err = out) }, ok);
                });
            }),
        );
    }

    fn do_open_location(&self, s: &Service) {
        let exe = services::exe_from_binpath(&s.binpath);
        if exe.is_empty() {
            self.toast(&t!("t_no_path"), false);
            return;
        }
        let (ok, out) = services::reveal_in_explorer(&exe);
        if !ok {
            self.toast(&t!("t_open_failed", err = out), false);
        }
    }

    fn do_delete_file(&self, s: &Service) {
        let exe = services::exe_from_binpath(&s.binpath);
        if exe.is_empty() {
            self.toast(&t!("t_no_path"), false);
            return;
        }
        self.confirm_file_delete(exe, "q_del_file_body");
    }

    /// Confirm, then move `path` to the Recycle Bin (never a Windows system file).
    fn confirm_file_delete(&self, path: String, body_key: &str) {
        if services::protected_file(&path) {
            self.toast(&t!("t_protected", path = path), false);
            return;
        }
        self.confirm(
            &t!("q_del_file_title"),
            &t!(body_key, path = path),
            &t!("delete"),
            true,
            Box::new(move |c: &Ctx| {
                c.run_steps(vec![Step::DeleteFile(path)], |c, r| {
                    let (ok, out) = r.last().cloned().unwrap_or((false, String::new()));
                    c.toast(&if ok { t!("t_file_deleted") } else { t!("t_file_failed", err = out) }, ok);
                });
            }),
        );
    }

    fn do_delete_both(&self, s: &Service) {
        let exe = services::exe_from_binpath(&s.binpath);
        if !exe.is_empty() && services::protected_file(&exe) {
            self.toast(&t!("t_protected", path = exe), false);
            return;
        }
        let name = s.name.clone();
        let shown_path = if exe.is_empty() { "—".to_string() } else { exe.clone() };
        self.confirm(
            &t!("q_del_both_title"),
            &t!("q_del_both_body", name = s.display, path = shown_path),
            &t!("delete_both"),
            true,
            Box::new(move |c: &Ctx| {
                let mut steps = vec![Step::Stop(name.clone()), Step::Backup(name.clone()), Step::Delete(name.clone())];
                if !exe.is_empty() {
                    steps.push(Step::DeleteFile(exe.clone())); // the file goes only with the service
                }
                let with_file = !exe.is_empty();
                c.run_steps(steps, move |c, r| {
                    let service_ok = r.len() >= 3 && r[..3].iter().all(|x| x.0);
                    let mut msg = if service_ok {
                        t!("t_service_deleted", name = name)
                    } else {
                        t!("t_delete_failed", err = r.last().map(|x| x.1.clone()).unwrap_or_default())
                    };
                    let mut all_ok = service_ok;
                    if service_ok && with_file {
                        let (fok, fout) = r.get(3).cloned().unwrap_or((false, String::new()));
                        msg += &if fok { t!("t_and_file") } else { t!("t_and_file_failed", err = fout) };
                        all_ok &= fok;
                    }
                    c.toast(&msg, all_ok);
                });
            }),
        );
    }

    fn pick_and_delete(&self) {
        let Some(path) = rfd::FileDialog::new().set_title(t!("tt_delete_file")).pick_file() else { return };
        self.confirm_file_delete(path.display().to_string(), "q_del_any_file_body");
    }

    // ---- filters ----------------------------------------------------------------
    fn set_status_filter(&self, value: &str) {
        if self.st.borrow().status == value {
            return;
        }
        self.st.borrow_mut().status = value.into();
        self.render_list();
    }

    /// Tapping the chosen tier again shows all.
    fn set_account_filter(&self, value: &str) {
        {
            let mut st = self.st.borrow_mut();
            st.account = if st.account == value { "all".into() } else { value.into() };
        }
        self.render_list();
    }

    fn on_search(&self, text: &str) {
        let generation = {
            let mut st = self.st.borrow_mut();
            st.query = text.to_string();
            st.search_gen += 1;
            st.search_gen
        };
        let me = self.clone();
        scope_common::after(SEARCH_DEBOUNCE_MS, move || {
            if me.st.borrow().search_gen == generation {
                me.render_list();
            }
        });
    }

    fn clear_filters(&self) {
        {
            let mut st = self.st.borrow_mut();
            st.query.clear();
            st.status = "all".into();
            st.account = "all".into();
            st.search_gen += 1;
        }
        self.app().global::<Ui>().set_query(SharedString::new());
        self.render_list();
    }

    fn toggle_list(&self) {
        let open = {
            let mut st = self.st.borrow_mut();
            st.list_open = !st.list_open;
            st.list_open
        };
        self.app().global::<Ui>().set_list_open(open);
    }

    // ---- render -----------------------------------------------------------------
    fn render_list(&self) {
        let mut st = self.st.borrow_mut();
        let (q, status, account) = (st.query.clone(), st.status.clone(), st.account.clone());
        st.shown = st.services.iter().enumerate().filter(|(_, s)| matches(s, &q, &status, &account)).map(|(i, _)| i).collect();
        let app = self.app();
        let ui = app.global::<Ui>();
        let all = &st.services;

        // overview
        let count = |risk: i32| all.iter().filter(|s| s.risk == risk).count() as i32;
        let tiers = [("system", "tier_system", 3), ("service", "tier_service", 2), ("user", "tier_user", 1)];
        ui.set_tiers(model(tiers.iter().map(|(key, label, risk)| Tier { key: ss(key), label: ss(t!(label)), n: count(*risk), risk: *risk }).collect()));
        let total = all.len() as i64;
        let running = all.iter().filter(|s| s.status == "running").count();
        ui.set_total(total as i32);
        ui.set_total_word(ss(i18n::plural(total, &t!("service_forms"), &i18n::lang())));
        ui.set_running_text(ss(t!("running_n", n = running)));

        // filters
        ui.set_status_filter(ss(&st.status));
        ui.set_account_filter(ss(&st.account));
        ui.set_list_open(st.list_open);
        ui.set_loaded(st.loaded);
        ui.set_count(ss(if st.loaded { st.shown.len().to_string() } else { String::new() }));

        // rows
        let empty = if !st.loaded {
            "loading"
        } else if all.is_empty() {
            "none"
        } else if st.shown.is_empty() {
            "nothing"
        } else {
            ""
        };
        ui.set_empty(ss(empty));
        let rows: Vec<SvcRow> = st
            .shown
            .iter()
            .map(|&i| {
                let s = &all[i];
                let mut summary = if s.account != "—" { s.account.clone() } else { account_label(&s.sec_label) };
                if !s.start.is_empty() {
                    summary += &format!(" · {}", start_label(&s.start));
                }
                let exe = services::exe_from_binpath(&s.binpath);
                SvcRow {
                    display: ss(&s.display),
                    summary: ss(summary),
                    path: ss(if exe.is_empty() { &s.name } else { &exe }),
                    status: ss(status_label(&s.status)),
                    running: s.status == "running",
                    risk: s.risk,
                }
            })
            .collect();
        ui.set_rows(model(rows));
    }

    fn render_chrome(&self) {
        let st = self.st.borrow();
        let app = self.app();
        let ui = app.global::<Ui>();
        ui.set_screen(ss(if st.settings.oobe_done { "app" } else { "oobe" }));
        ui.set_oobe_step(st.oobe_step);
        ui.set_step_text(ss(t!("o_step", i = 1, n = 1)));
        ui.set_hello(ss(t!("hello", name = st.display_name)));
        ui.set_machine(ss(&st.machine));
        ui.set_admin(st.admin);
        ui.set_footer(ss(format!("{APP_NAME} {APP_VERSION} · made by bpsx444")));
    }

    fn render_all(&self) {
        self.render_chrome();
        self.render_list();
        self.render_settings();
        // an open service sheet shows translated labels too
        let svc = self.st.borrow().sheet_svc.clone();
        let sheet = self.app().global::<Ui>().get_sheet();
        match (sheet.as_str(), svc) {
            ("service", Some(s)) => self.open_service(s),
            ("about", _) => self.open_about(),
            _ => {}
        }
    }

    // ---- OOBE -------------------------------------------------------------------
    fn oobe_go(&self, step: i32) {
        self.st.borrow_mut().oobe_step = step;
        self.render_chrome();
    }

    fn finish_oobe(&self) {
        self.st.borrow_mut().settings.oobe_done = true;
        self.save_settings();
        self.render_chrome();
        self.app().invoke_focus_keys();
        self.reload();
    }

    // ---- keys ---------------------------------------------------------------------
    fn on_key(&self, text: &str, ctrl: bool) -> bool {
        use slint::platform::Key;
        let is = |k: Key| text == SharedString::from(k).as_str();
        let app = self.app();
        let ui = app.global::<Ui>();
        if is(Key::Escape) {
            if ui.get_picker_open() {
                self.picker_close(false);
            } else if ui.get_confirm_open() {
                self.confirm_close(false);
            } else if !ui.get_sheet().is_empty() {
                self.close_sheet();
            } else if !self.st.borrow().query.is_empty() {
                self.clear_query();
            } else {
                return false;
            }
            return true;
        }
        if ui.get_screen() != "app" || ui.get_picker_open() || ui.get_confirm_open() {
            return false;
        }
        let f = text.chars().next().map(|c| c.eq_ignore_ascii_case(&'f') || c as u32 == 6).unwrap_or(false) && text.chars().count() == 1;
        if is(Key::F5) {
            self.reload();
        } else if ctrl && f {
            self.close_sheet();
            app.invoke_focus_search();
        } else {
            return false;
        }
        true
    }

    fn clear_query(&self) {
        {
            let mut st = self.st.borrow_mut();
            st.query.clear();
            st.search_gen += 1;
        }
        self.app().global::<Ui>().set_query(SharedString::new());
        self.render_list();
    }

    // ---- wiring -------------------------------------------------------------------
    fn wire(&self) {
        let app = self.app();
        let ui = app.global::<Ui>();
        macro_rules! on {
            ($setter:ident, |$c:ident $(, $arg:ident)*| $body:expr) => {{
                let me = self.clone();
                ui.$setter(move |$($arg),*| {
                    let $c = &me;
                    $body
                });
            }};
        }
        on!(on_reload, |c| c.reload());
        on!(on_pick_file, |c| c.pick_and_delete());
        on!(on_open_settings, |c| c.open_settings());
        on!(on_open_about, |c| c.open_about());
        on!(on_filter_status, |c, v| c.set_status_filter(&v));
        on!(on_filter_account, |c, v| c.set_account_filter(&v));
        on!(on_search_edited, |c, v| c.on_search(&v));
        on!(on_clear_filters, |c| c.clear_filters());
        on!(on_toggle_list, |c| c.toggle_list());
        on!(on_row_clicked, |c, i| {
            let s = {
                let st = c.st.borrow();
                st.shown.get(i as usize).and_then(|&k| st.services.get(k)).cloned()
            };
            if let Some(s) = s {
                c.open_service(s);
            }
        });
        on!(on_sheet_close, |c| c.close_sheet());
        on!(on_sheet_button, |c, i| c.sheet_button(i as usize));
        on!(on_confirm_yes, |c| c.confirm_close(true));
        on!(on_confirm_cancel, |c| c.confirm_close(false));
        on!(on_set_mode_picked, |c, i| c.set_mode(THEMES[(i as usize).min(2)]));
        on!(on_set_accent_picked, |c, i| c.set_accent(ACCENTS[(i as usize).min(1)]));
        on!(on_set_lang_picked, |c, i| c.set_language(LANGS[(i as usize).min(5)]));
        on!(on_set_notif_toggled, |c, v| c.set_notifications(v));
        on!(on_set_change, |c| c.open_color_picker());
        on!(on_set_reset, |c| c.set_accent_color(""));
        on!(on_picker_apply, |c| c.picker_close(true));
        on!(on_picker_cancel, |c| c.picker_close(false));
        on!(on_oobe_go, |c, i| c.oobe_go(i));
        on!(on_oobe_finish, |c| c.finish_oobe());
        on!(on_key, |c, e| c.on_key(&e.text, e.modifiers.control));
    }
}

// ---------------------------------------------------------------------------
//  Self-test (SERVICESCOPE_SELFTEST=1)
// ---------------------------------------------------------------------------
type TestStep = (&'static str, fn(&Ctx));

fn selftest_steps() -> Vec<TestStep> {
    vec![
        ("oobe step 1", |c| c.oobe_go(1)),
        ("finish oobe", |c| {
            if !c.st.borrow().settings.oobe_done {
                c.finish_oobe()
            }
        }),
        ("settings", |c| c.open_settings()),
        ("close settings", |c| c.close_sheet()),
        ("dark", |c| c.set_mode("dark")),
        ("light", |c| c.set_mode("light")),
        ("about", |c| c.open_about()),
        ("close about", |c| c.close_sheet()),
        ("custom accent", |c| c.set_accent_color("#7A3CFF")),
        ("colour picker", |c| c.open_color_picker()),
        ("close picker", |c| c.picker_close(false)),
        ("windows accent", |c| c.set_accent_color(palette::WINDOWS)),
        ("reset accent", |c| c.set_accent_color("")),
        ("filter running", |c| c.set_status_filter("running")),
        ("filter system", |c| c.set_account_filter("system")),
        ("collapse list", |c| c.toggle_list()),
        ("expand list", |c| c.toggle_list()),
        ("clear filters", |c| c.clear_filters()),
        ("service sheet", |c| {
            let s = c.st.borrow().services.first().cloned();
            if let Some(s) = s {
                c.open_service(s);
            }
        }),
        ("close service sheet", |c| c.close_sheet()),
        ("confirm", |c| c.confirm("Test", "Body", "OK", true, Box::new(|_| {}))),
        ("cancel confirm", |c| c.confirm_close(false)),
        ("language uk", |c| c.set_language("uk")),
        ("language es", |c| c.set_language("es")),
        ("language zh", |c| c.set_language("zh")),
        ("language auto", |c| c.set_language("auto")),
        ("system theme", |c| c.set_mode("system")),
    ]
}

fn run_selftest(steps: Rc<Vec<TestStep>>, i: usize) {
    let Some((name, step)) = steps.get(i).copied() else {
        println!("[selftest] done");
        with_ctx(|c| {
            if let Ok(path) = std::env::var("SERVICESCOPE_SCREENSHOT") {
                let _ = scope_common::snapshot(c.app().window(), &path);
            }
            if std::env::var_os("SERVICESCOPE_SELFTEST_EXIT").is_some() {
                let _ = c.app().hide();
                let _ = slint::quit_event_loop();
            }
        });
        return;
    };
    with_ctx(|c| match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| step(c))) {
        Ok(()) => println!("[selftest] ok   {name}"),
        Err(_) => println!("[selftest] FAIL {name}"),
    });
    scope_common::after(500, move || run_selftest(steps, i + 1));
}

// ---------------------------------------------------------------------------
//  Main
// ---------------------------------------------------------------------------
/// The language tables, with the shared controls' English phrases added.
fn lang_tables() -> Vec<(&'static str, String)> {
    let raw = [
        ("en", include_str!("../lang/en.json")),
        ("ru", include_str!("../lang/ru.json")),
        ("uk", include_str!("../lang/uk.json")),
        ("es", include_str!("../lang/es.json")),
        ("zh", include_str!("../lang/zh.json")),
    ];
    let en: Map<String, Value> = serde_json::from_str(raw[0].1).expect("lang en");
    raw.iter()
        .map(|(code, json)| {
            let mut table: Map<String, Value> = serde_json::from_str(json).unwrap_or_else(|e| panic!("lang {code}: {e}"));
            for (phrase, key) in ALIASES {
                if let Some(v) = table.get(key).or_else(|| en.get(key)).cloned() {
                    table.entry(phrase).or_insert(v);
                }
            }
            (*code, serde_json::to_string(&table).unwrap())
        })
        .collect()
}

fn main() {
    let tables = lang_tables();
    let refs: Vec<(&str, &str)> = tables.iter().map(|(c, j)| (*c, j.as_str())).collect();
    i18n::init(&refs);

    let data_dir = cfg::data_dir(APP_NAME);
    let settings_path = cfg::settings_path("SERVICESCOPE_SETTINGS", &data_dir);
    let (mut settings, issue) = load_settings(&settings_path);
    if std::env::args().any(|a| a == "--reset") {
        settings.oobe_done = false;
    }
    let system_lang = win::ui_language();
    let lang = i18n::set_language(&settings.language, &system_lang);

    let app = AppWindow::new().expect("cannot create the window");
    app.global::<T>().on_lookup(|text, lang| ss(i18n::lookup(&text, &lang)));
    app.global::<T>().set_lang(ss(&lang));
    app.global::<Theme>().set_reduced(scope_common::reduced_motion());

    let oobe_done = settings.oobe_done;
    let state = State {
        settings,
        settings_path: settings_path.clone(),
        admin: win::is_admin(),
        display_name: display_name(),
        machine: machine(),
        system_lang,
        services: Vec::new(),
        loaded: false,
        busy: false,
        oobe_step: 0,
        query: String::new(),
        status: "all".into(),
        account: "all".into(),
        list_open: true,
        shown: Vec::new(),
        search_gen: 0,
        sheet_svc: None,
        sheet_acts: Vec::new(),
        sheet_gen: 0,
        confirm: None,
        toast_gen: 0,
        picker: Rc::new(RefCell::new(None)),
        picker_show: None,
        system_dark: false,
    };
    let ctx = Ctx { st: Rc::new(RefCell::new(state)), app: app.as_weak() };
    CTX.with(|c| *c.borrow_mut() = Some(ctx.clone()));

    let picker_state = ctx.st.borrow().picker.clone();
    let show = scope_common::wire_picker!(app, PickerBridge, PickerView, picker_state);
    ctx.st.borrow_mut().picker_show = Some(show);

    ctx.wire();
    ctx.apply_theme();
    ctx.render_all();
    if oobe_done {
        ctx.reload(); // off the UI thread, so the window opens instantly
    }
    if let Some(issue) = issue {
        let path = issue.bad.unwrap_or_else(|| settings_path.clone()).display().to_string();
        let key = if issue.restored { "t_settings_restored" } else { "t_settings_reset" };
        ctx.toast(&t!(key, path = path), false);
    }

    // The "system" theme follows Windows while the app is open.
    let theme_timer = slint::Timer::default();
    theme_timer.start(slint::TimerMode::Repeated, Duration::from_secs(2), || {
        with_ctx(|c| {
            let changed = {
                let st = c.st.borrow();
                st.settings.mode == "system" && st.system_dark != palette::system_dark()
            };
            if changed {
                c.apply_theme();
            }
        })
    });

    if std::env::var_os("SERVICESCOPE_SELFTEST").is_some() {
        let steps = Rc::new(selftest_steps());
        scope_common::after(1500, move || run_selftest(steps, 0));
    } else if let Ok(path) = std::env::var("SERVICESCOPE_SCREENSHOT") {
        scope_common::after(2500, move || {
            with_ctx(|c| {
                let _ = scope_common::snapshot(c.app().window(), &path);
            })
        });
    }

    app.run().expect("event loop failed");
    CTX.with(|c| *c.borrow_mut() = None);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn svc(name: &str, status: &str, risk: i32) -> Service {
        Service { name: name.into(), display: name.to_uppercase(), status: status.into(), account: "LocalSystem".into(), risk, ..Default::default() }
    }

    #[test]
    fn filters() {
        let s = svc("wuauserv", "running", 3);
        assert!(matches(&s, "", "all", "all"));
        assert!(matches(&s, "WUAU", "running", "system"));
        assert!(matches(&s, "localsys", "all", "all"));
        assert!(!matches(&s, "x", "all", "all"));
        assert!(!matches(&s, "", "stopped", "all"));
        assert!(!matches(&s, "", "all", "user"));
        let p = svc("spooler", "paused", 1);
        assert!(matches(&p, "", "stopped", "user")); // "stopped" = not running
    }

    #[test]
    fn tables_have_aliases() {
        for (code, json) in lang_tables() {
            let m: Map<String, Value> = serde_json::from_str(&json).unwrap();
            for (phrase, _) in ALIASES {
                assert!(m.contains_key(phrase), "{code}: {phrase}");
            }
        }
    }
}
