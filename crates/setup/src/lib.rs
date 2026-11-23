//! The installer of SpecScope, ServiceScope and NLightin (setup.py of each Python app;
//! one binary per app, same flow and look).
//!
//! ```text
//! setup.exe                 find <App>.exe (beside setup.exe or in Downloads), install
//! setup.exe --uninstall     remove it (also used by "Apps & features")
//! ```
//!
//! 1. Runs without admin rights and looks for <App>.exe next to itself, then in the
//!    current user's Downloads folder (resolved through SHGetKnownFolderPath).
//! 2. Found -> "Install" asks for administrator rights (UAC) and an elevated copy of this
//!    program copies the app to %ProgramFiles%\<App>, creates Start menu + desktop
//!    shortcuts and registers an uninstaller (a copy of itself). NLightin also brings the
//!    OpenRGB folder lying beside it and creates the startup task, once: an update leaves
//!    it off if the user turned it off in the app.
//!    Not found -> "Search again" / "Cancel".
//! 3. Uninstall removes only what the installer created; settings in %LOCALAPPDATA% stay.
//!
//! Only the exact files the installer was built with are installed: build.rs compiles
//! their SHA-256 in, and the elevated copy checks what it copied before replacing anything.

use std::collections::{BTreeMap, HashMap};
use std::io::Read as _;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use winreg::RegKey;
use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_64KEY, KEY_WRITE};

use scope_common::palette::{self, Neutrals};
use scope_common::win;

#[path = "../../nlightin/src/autostart.rs"]
mod autostart;

slint::include_modules!();

const UNINSTALLER: &str = "uninstall.exe";
const PUBLISHER: &str = "bpsx444";
const OPENRGB_DIR: &str = "OpenRGB";
/// OpenRGB config + log of NLightin's startup task.
const SYSTEM_DIR: &str = "system";
/// Uninstall key value: the installer made the startup task.
const TASK_MARK: &str = "StartupTaskCreated";
const PAWNIO_URL: &str = "https://pawnio.eu/";

/// One app the installer is built for.
pub struct App {
    pub name: &'static str,
    /// The shortcut's description.
    pub description: &'static str,
    /// NLightin: the OpenRGB folder, the startup task and the PawnIO hint.
    pub openrgb: bool,
    /// [(language, JSON table)]: "en" first.
    pub lang: &'static [(&'static str, &'static str)],
    /// [(relative path, SHA-256)] of what this setup.exe may install.
    pub manifest: &'static [(&'static str, &'static str)],
    pub logo: &'static [u8],
}

impl App {
    fn exe(&self) -> String {
        format!("{}.exe", self.name)
    }
    fn uninstall_key(&self) -> String {
        format!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{}", self.name)
    }
    fn install_dir(&self) -> PathBuf {
        win::known_folder(win::FOLDERID_PROGRAM_FILES)
            .unwrap_or_else(|_| PathBuf::from(env::var_os("ProgramFiles").unwrap_or_else(|| r"C:\Program Files".into())))
            .join(self.name)
    }
}

pub const SPECSCOPE_MANIFEST: &[(&str, &str)] = include!(concat!(env!("OUT_DIR"), "/manifest_specscope.rs"));
pub const SERVICESCOPE_MANIFEST: &[(&str, &str)] = include!(concat!(env!("OUT_DIR"), "/manifest_servicescope.rs"));
pub const NLIGHTIN_MANIFEST: &[(&str, &str)] = include!(concat!(env!("OUT_DIR"), "/manifest_nlightin.rs"));

// ---------------------------------------------------------------------------
//  Strings
// ---------------------------------------------------------------------------
struct Texts {
    table: HashMap<String, String>,
    en: HashMap<String, String>,
}

impl Texts {
    /// Russian / Ukrainian / Spanish / Chinese Windows get their table, the rest English.
    fn new(app: &App) -> Texts {
        let parse = |json: &str| serde_json::from_str::<HashMap<String, String>>(json).unwrap_or_default();
        let code = win::ui_language().split('-').next().unwrap_or("en").to_lowercase();
        let en = app.lang.iter().find(|(c, _)| *c == "en").map(|(_, j)| parse(j)).unwrap_or_default();
        let table = app.lang.iter().find(|(c, _)| *c == code).map(|(_, j)| parse(j)).unwrap_or_else(|| en.clone());
        Texts { table, en }
    }

    fn t(&self, key: &str) -> String {
        self.table.get(key).or_else(|| self.en.get(key)).cloned().unwrap_or_else(|| key.to_string())
    }

    fn tf(&self, key: &str, args: &[(&str, &str)]) -> String {
        let args: Vec<(&str, String)> = args.iter().map(|(k, v)| (*k, v.to_string())).collect();
        scope_common::i18n::format_holes(&self.t(key), &args)
    }
}

// ---------------------------------------------------------------------------
//  Verification
// ---------------------------------------------------------------------------
fn sha256(path: &Path) -> Option<String> {
    let mut f = fs::File::open(path).ok()?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Some(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// The EXE this setup.exe was built with. The version resource alone can be faked.
fn genuine(app: &App, path: &Path) -> bool {
    let want = app.manifest.iter().find(|(p, _)| *p == app.exe()).map(|(_, h)| *h);
    want.is_some() && sha256(path).as_deref() == want
}

fn files_under(dir: &Path, base: &Path, out: &mut BTreeMap<String, PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            files_under(&p, base, out);
        } else if let Ok(rel) = p.strip_prefix(base) {
            out.insert(rel.to_string_lossy().replace('\\', "/"), p.clone());
        }
    }
}

/// Exactly the OpenRGB files this setup.exe was built with: they run as SYSTEM.
fn genuine_openrgb(app: &App, folder: &Path) -> bool {
    let prefix = format!("{OPENRGB_DIR}/");
    let expected: BTreeMap<&str, &str> = app.manifest.iter().filter_map(|(p, h)| p.strip_prefix(&prefix).map(|r| (r, *h))).collect();
    let mut found = BTreeMap::new();
    files_under(folder, folder, &mut found);
    found.len() == expected.len() && found.iter().all(|(rel, path)| expected.get(rel.as_str()).copied() == sha256(path).as_deref())
}

// ---------------------------------------------------------------------------
//  Search
// ---------------------------------------------------------------------------
fn own_folder() -> PathBuf {
    env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)).unwrap_or_else(|| PathBuf::from("."))
}

fn product_is(path: &Path, name: &str) -> bool {
    win::file_version_info(path).0.as_deref() == Some(name)
}

/// <App>.exe next to setup.exe (the installer folder) wins. Otherwise the newest
/// <app>*.exe in Downloads (or one folder deep, e.g. an extracted archive). It must be
/// the EXE this setup.exe was built with. Returns (path, version).
fn find_app(app: &App) -> Option<(PathBuf, String)> {
    let version = |p: &Path| win::file_version_info(p).1.unwrap_or_else(|| "?".into());
    let beside = own_folder().join(app.exe());
    if beside.is_file() && product_is(&beside, app.name) && genuine(app, &beside) {
        return Some((beside.clone(), version(&beside)));
    }
    let downloads = win::known_folder(win::FOLDERID_DOWNLOADS).ok()?;
    let mut dirs = vec![downloads.clone()];
    dirs.extend(fs::read_dir(&downloads).ok()?.flatten().filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false)).map(|e| e.path()));
    let prefix = app.name.to_lowercase();
    let mut found: Vec<(std::time::SystemTime, PathBuf)> = Vec::new();
    for d in dirs {
        let Ok(entries) = fs::read_dir(&d) else { continue };
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().to_lowercase();
            let path = e.path();
            if path.is_file() && name.starts_with(&prefix) && name.ends_with(".exe") && !name.contains("setup") && !name.contains("uninstall") && product_is(&path, app.name) && genuine(app, &path) {
                let time = e.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH);
                found.push((time, path));
            }
        }
    }
    let (_, path) = found.into_iter().max_by_key(|f| f.0)?;
    let v = version(&path);
    Some((path, v))
}

// ---------------------------------------------------------------------------
//  Elevated work
// ---------------------------------------------------------------------------
fn create_shortcut(lnk: &Path, target: &Path, description: &str) -> Result<(), String> {
    // WScript.Shell via PowerShell; paths go through env vars, so no quoting issues.
    let script = "$s=(New-Object -ComObject WScript.Shell).CreateShortcut($env:SS_LNK);\
                  $s.TargetPath=$env:SS_TARGET;$s.WorkingDirectory=$env:SS_DIR;\
                  $s.IconLocation=$env:SS_TARGET;$s.Description=$env:SS_DESC;$s.Save()";
    let out = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .env("SS_LNK", lnk)
        .env("SS_TARGET", target)
        .env("SS_DIR", target.parent().unwrap_or(Path::new(".")))
        .env("SS_DESC", description)
        .creation_flags(win::NO_WINDOW)
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() { Ok(()) } else { Err(win::oem_decode(&out.stderr).trim().to_string()) }
}

fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    fs::create_dir_all(to)?;
    for e in fs::read_dir(from)? {
        let e = e?;
        let dest = to.join(e.file_name());
        if e.file_type()?.is_dir() {
            copy_tree(&e.path(), &dest)?;
        } else {
            fs::copy(e.path(), dest)?;
        }
    }
    Ok(())
}

fn dir_size(dir: &Path) -> u64 {
    let mut files = BTreeMap::new();
    files_under(dir, dir, &mut files);
    files.values().filter_map(|p| fs::metadata(p).ok()).map(|m| m.len()).sum()
}

/// A file another process holds (the app running).
fn in_use(e: &std::io::Error) -> bool {
    e.kind() == std::io::ErrorKind::PermissionDenied || matches!(e.raw_os_error(), Some(5 | 32 | 33))
}

/// Runs elevated, before the Uninstall key is rewritten. (made, error). Once the
/// installer has made the task, a missing task means the user removed it.
fn create_startup_task(app: &App, target: &Path, data_dir: &Path) -> (bool, String) {
    let marked = RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey_with_flags(app.uninstall_key(), KEY_READ | KEY_WOW64_64KEY)
        .and_then(|k| k.get_value::<u32, _>(TASK_MARK))
        .map(|v| v != 0)
        .unwrap_or(false);
    if marked && !autostart::enabled() {
        return (false, String::new());
    }
    match autostart::enable(data_dir, Some(target)) {
        Ok(()) => (true, String::new()),
        Err(e) => (false, e.to_string()),
    }
}

struct Outcome {
    ok: bool,
    error: String,
    target: String,
    startup: bool,
    startup_error: String,
}

fn install_files(app: &App, source: &Path, desktop: &str, data_dir: &str, r: &mut Outcome) -> Result<(), String> {
    let target_dir = app.install_dir();
    fs::create_dir_all(&target_dir).map_err(|e| e.to_string())?;
    let target = target_dir.join(app.exe());
    let tmp = target_dir.join(format!("{}.new", app.exe()));
    fs::copy(source, &tmp).map_err(|e| e.to_string())?;

    let bundled = source.parent().unwrap_or(Path::new(".")).join(OPENRGB_DIR);
    let has_openrgb = app.openrgb && bundled.join("OpenRGB.exe").is_file();
    let (new, old, stale) = (target_dir.join(format!("{OPENRGB_DIR}.new")), target_dir.join(OPENRGB_DIR), target_dir.join(format!("{OPENRGB_DIR}.old")));
    if has_openrgb {
        let _ = fs::remove_dir_all(&new);
        let _ = fs::remove_dir_all(&stale);
        copy_tree(&bundled, &new).map_err(|e| e.to_string())?;
    }
    // Checked here, before anything is replaced: only administrators can write to these
    // copies, and the startup task runs them as SYSTEM.
    if !genuine(app, &tmp) || (has_openrgb && !genuine_openrgb(app, &new)) {
        let _ = fs::remove_file(&tmp);
        let _ = fs::remove_dir_all(&new);
        r.error = "tampered".into();
        return Err("tampered".into());
    }
    if app.openrgb {
        autostart::stop(); // a running task would hold the OpenRGB files
    }
    if let Err(e) = fs::rename(&tmp, &target) {
        let _ = fs::remove_file(&tmp);
        let _ = fs::remove_dir_all(&new);
        if in_use(&e) {
            r.error = "in_use".into();
        }
        return Err(e.to_string());
    }
    if has_openrgb {
        // The new copy sits beside the old one, then they swap by renaming: an OpenRGB
        // still running can't leave it half deleted (its locked files stay in .old
        // until the next install).
        if old.is_dir()
            && let Err(e) = fs::rename(&old, &stale)
        {
            let _ = fs::remove_dir_all(&new);
            if in_use(&e) {
                r.error = "in_use".into();
            }
            return Err(e.to_string());
        }
        fs::rename(&new, &old).map_err(|e| e.to_string())?;
        let _ = fs::remove_dir_all(&stale);
    }
    let uninstaller = target_dir.join(UNINSTALLER);
    if let Ok(me) = env::current_exe() {
        fs::copy(me, &uninstaller).map_err(|e| e.to_string())?;
    }

    let programs = win::known_folder(win::FOLDERID_COMMON_PROGRAMS).map_err(|e| e.to_string())?;
    let mut shortcuts = vec![programs.join(format!("{}.lnk", app.name))];
    if !desktop.is_empty() {
        // Same name as an older shortcut, so it now points at the installed copy.
        shortcuts.push(Path::new(desktop).join(format!("{}.lnk", app.name)));
    }
    for lnk in &shortcuts {
        create_shortcut(lnk, &target, app.description)?;
    }

    let version = win::file_version_info(&target).1.unwrap_or_default();
    let size_kb = (dir_size(&target_dir) / 1024) as u32;
    if app.openrgb {
        (r.startup, r.startup_error) = create_startup_task(app, &target, Path::new(data_dir));
    }
    let (key, _) = RegKey::predef(HKEY_LOCAL_MACHINE).create_subkey_with_flags(app.uninstall_key(), KEY_WRITE | KEY_WOW64_64KEY).map_err(|e| e.to_string())?;
    let sz = |name: &str, v: &str| key.set_value(name, &v.to_string());
    let dw = |name: &str, v: u32| key.set_value(name, &v);
    sz("DisplayName", app.name).map_err(|e| e.to_string())?;
    sz("DisplayVersion", &version).map_err(|e| e.to_string())?;
    sz("Publisher", PUBLISHER).map_err(|e| e.to_string())?;
    sz("InstallLocation", &target_dir.display().to_string()).map_err(|e| e.to_string())?;
    sz("DisplayIcon", &target.display().to_string()).map_err(|e| e.to_string())?;
    sz("UninstallString", &format!("\"{}\" --uninstall", uninstaller.display())).map_err(|e| e.to_string())?;
    dw("NoModify", 1).map_err(|e| e.to_string())?;
    dw("NoRepair", 1).map_err(|e| e.to_string())?;
    dw("EstimatedSize", size_kb).map_err(|e| e.to_string())?;
    let links: Vec<String> = shortcuts.iter().map(|p| p.display().to_string()).collect();
    key.set_value("Shortcuts", &links).map_err(|e| e.to_string())?;
    if r.startup {
        dw(TASK_MARK, 1).map_err(|e| e.to_string())?;
    }
    r.target = target_dir.display().to_string();
    Ok(())
}

/// Runs elevated. Writes {"ok", "error", "target", "startup", "startup_error"} to
/// result_file. A startup task that fails doesn't fail the install.
fn do_install(app: &App, source: &str, desktop: &str, data_dir: &str, result_file: &str) -> i32 {
    let mut r = Outcome { ok: false, error: String::new(), target: String::new(), startup: false, startup_error: String::new() };
    match install_files(app, Path::new(source), desktop, data_dir, &mut r) {
        Ok(()) => r.ok = true,
        Err(e) if r.error.is_empty() => r.error = e,
        Err(_) => {}
    }
    let v = json!({"ok": r.ok, "error": r.error, "target": r.target, "startup": r.startup, "startup_error": r.startup_error});
    let _ = fs::write(result_file, v.to_string());
    if r.ok { 0 } else { 1 }
}

/// Runs elevated. Removes only what the installer created.
fn do_uninstall(app: &App, tx: &Texts) -> i32 {
    let title = tx.t("title");
    let key = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey_with_flags(app.uninstall_key(), KEY_READ | KEY_WOW64_64KEY);
    let Ok(key) = key else {
        win::message_box(&tx.t("un_missing"), &title, false, false);
        return 1;
    };
    let location: String = key.get_value("InstallLocation").unwrap_or_default();
    let shortcuts: Vec<String> = key.get_value("Shortcuts").unwrap_or_default();
    drop(key);
    let expected = app.install_dir();
    if win::normpath(&location).to_lowercase() != win::normpath(&expected.display().to_string()).to_lowercase() {
        win::message_box(&tx.tf("un_failed", &[("err", &format!("Unexpected install location: {location}"))]), &title, true, false);
        return 1;
    }
    let location = PathBuf::from(location);
    let result = (|| -> Result<(), String> {
        if app.openrgb {
            autostart::disable().map_err(|e| e.to_string())?;
        }
        for lnk in &shortcuts {
            let p = Path::new(lnk);
            if lnk.to_lowercase().ends_with(".lnk") && p.is_file() {
                fs::remove_file(p).map_err(|e| e.to_string())?;
            }
        }
        let exe = location.join(app.exe());
        if exe.is_file() {
            fs::remove_file(&exe).map_err(|e| e.to_string())?;
        }
        if app.openrgb {
            for suffix in ["", ".new", ".old"] {
                let _ = fs::remove_dir_all(location.join(format!("{OPENRGB_DIR}{suffix}")));
            }
            let _ = fs::remove_dir_all(location.join(SYSTEM_DIR));
        }
        RegKey::predef(HKEY_LOCAL_MACHINE)
            .open_subkey_with_flags(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall", KEY_WRITE | KEY_WOW64_64KEY)
            .and_then(|k| k.delete_subkey_all(app.name))
            .map_err(|e| e.to_string())
    })();
    if let Err(e) = result {
        win::message_box(&tx.tf("un_failed", &[("err", &e)]), &title, true, false);
        return 1;
    }
    // The running uninstaller can't delete itself: remove it (and the folder, only if
    // it is empty) a moment after this process exits. The line runs through cmd: the
    // location is pinned to install_dir() above, but refuse a shell metacharacter
    // outright, so a tampered value can never turn the cleanup into a command.
    let me = location.join(UNINSTALLER).display().to_string();
    let loc = location.display().to_string();
    if me.chars().any(|c| "\"&|<>^%\n\r".contains(c)) {
        win::message_box(&tx.tf("un_failed", &[("err", "unsafe install path")]), &title, true, false);
        return 1;
    }
    let _ = Command::new("cmd")
        .raw_arg(format!("/c ping -n 3 127.0.0.1 >nul & del /f /q \"{me}\" & rmdir \"{loc}\""))
        .current_dir(env::temp_dir())
        .creation_flags(win::NO_WINDOW)
        .spawn();
    win::message_box(&tx.t("un_done"), &title, false, false);
    0
}

// ---------------------------------------------------------------------------
//  Window
// ---------------------------------------------------------------------------
#[derive(Clone, Copy)]
enum Act {
    Cancel,
    Search,
    Install,
    Launch,
    PawnIo,
}

struct Ui {
    win: SetupWindow,
    tx: Texts,
    app: &'static App,
    acts: std::cell::RefCell<Vec<Act>>,
    found: std::cell::RefCell<Option<PathBuf>>,
    target: std::cell::RefCell<String>,
}

impl Ui {
    fn show(&self, heading: &str, body: &str, buttons: Vec<(String, bool, Act)>, busy: bool, error: bool) {
        self.win.set_heading(heading.into());
        self.win.set_body(body.into());
        self.win.set_busy(busy);
        self.win.set_error(error);
        let model: Vec<SetupBtn> = buttons.iter().map(|(t, p, _)| SetupBtn { text: SharedString::from(t.as_str()), primary: *p }).collect();
        self.win.set_buttons(ModelRc::new(VecModel::from(model)));
        *self.acts.borrow_mut() = buttons.into_iter().map(|b| b.2).collect();
    }

    fn search(self: &std::rc::Rc<Self>) {
        let tx = &self.tx;
        self.show(&tx.t("searching"), "", Vec::new(), true, false);
        let app = self.app;
        std::thread::spawn(move || {
            let found = find_app(app);
            let _ = slint::invoke_from_event_loop(move || with_ui(|ui| ui.searched(found)));
        });
    }

    fn searched(&self, found: Option<(PathBuf, String)>) {
        let tx = &self.tx;
        let Some((path, version)) = found else {
            self.show(&tx.t("not_found"), &tx.t("not_found_body"), vec![(tx.t("cancel"), false, Act::Cancel), (tx.t("retry_search"), true, Act::Search)], false, true);
            return;
        };
        let body = tx.tf("found_body", &[("version", &version), ("path", &path.display().to_string()), ("target", &self.app.install_dir().display().to_string())]);
        *self.found.borrow_mut() = Some(path);
        self.show(&tx.t("found"), &body, vec![(tx.t("cancel"), false, Act::Cancel), (tx.t("install"), true, Act::Install)], false, false);
    }

    fn install(self: &std::rc::Rc<Self>) {
        let Some(source) = self.found.borrow().clone() else { return };
        self.show(&self.tx.t("installing"), &self.tx.t("installing_body"), Vec::new(), true, false);
        let app = self.app;
        std::thread::spawn(move || {
            let result = env::temp_dir().join(format!("{}-setup-{}.json", app.name.to_lowercase(), std::process::id()));
            let _ = fs::remove_file(&result);
            // Asked here, not in the elevated copy: an administrator's password typed at
            // the UAC prompt would give that administrator's folders.
            let desktop = win::known_folder(win::FOLDERID_DESKTOP).map(|p| p.display().to_string()).unwrap_or_default();
            let data_dir = win::known_folder(win::FOLDERID_LOCAL_APP_DATA).map(|p| p.join(app.name).display().to_string()).unwrap_or_default();
            let args: Vec<String> = vec![
                "--install".into(),
                source.display().to_string(),
                "--desktop".into(),
                desktop,
                "--data".into(),
                data_dir,
                "--result".into(),
                result.display().to_string(),
            ];
            let exe = env::current_exe().unwrap_or_default();
            let outcome: Value = match win::run_elevated(&exe, &args, true, false) {
                Ok(_) => fs::read_to_string(&result).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_else(|| json!({"ok": false, "error": "?"})),
                Err(win::ElevateError::Declined) => json!({"ok": false, "error": "uac_denied"}),
                Err(e) => json!({"ok": false, "error": e.to_string()}),
            };
            let _ = fs::remove_file(&result);
            let _ = slint::invoke_from_event_loop(move || with_ui(|ui| ui.installed(outcome)));
        });
    }

    fn installed(&self, o: Value) {
        let tx = &self.tx;
        let s = |k: &str| o.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        if o.get("ok").and_then(Value::as_bool).unwrap_or(false) {
            let target = s("target");
            let mut body = tx.tf("done_body", &[("target", &target)]);
            let mut buttons = vec![(tx.t("close"), false, Act::Cancel), (tx.t("launch"), true, Act::Launch)];
            if self.app.openrgb {
                if !s("startup_error").is_empty() {
                    body += &tx.tf("startup_failed", &[("err", &s("startup_error"))]);
                }
                if !pawnio_installed() {
                    body += &tx.t("pawnio");
                    buttons.insert(0, (tx.t("get_pawnio"), false, Act::PawnIo));
                }
            }
            *self.target.borrow_mut() = target;
            self.show(&tx.t("done"), &body, buttons, false, false);
            return;
        }
        let err = s("error");
        let body = if ["uac_denied", "in_use", "tampered"].contains(&err.as_str()) { tx.t(&err) } else { err };
        self.show(&tx.t("failed"), &body, vec![(tx.t("close"), false, Act::Cancel), (tx.t("retry"), true, Act::Install)], false, true);
    }

    fn clicked(self: &std::rc::Rc<Self>, i: usize) {
        let act = self.acts.borrow().get(i).copied();
        match act {
            Some(Act::Cancel) => {
                let _ = slint::quit_event_loop();
            }
            Some(Act::Search) => self.search(),
            Some(Act::Install) => self.install(),
            Some(Act::Launch) => {
                let exe = Path::new(&*self.target.borrow()).join(self.app.exe());
                win::shell_open(&exe.display().to_string());
                let _ = slint::quit_event_loop();
            }
            Some(Act::PawnIo) => {
                win::shell_open(PAWNIO_URL);
            }
            None => {}
        }
    }
}

thread_local! {
    static UI: std::cell::RefCell<Option<std::rc::Rc<Ui>>> = const { std::cell::RefCell::new(None) };
}

/// Run `f` with the window (on the UI thread, after a worker finished).
fn with_ui(f: impl FnOnce(&std::rc::Rc<Ui>)) {
    let ui = UI.with(|u| u.borrow().clone());
    if let Some(ui) = ui {
        f(&ui);
    }
}

fn pawnio_installed() -> bool {
    RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(r"SYSTEM\CurrentControlSet\Services\PawnIO").is_ok()
}

fn arg(name: &str) -> Option<String> {
    let args: Vec<String> = env::args().collect();
    args.iter().position(|a| a == name).map(|i| args.get(i + 1).cloned().unwrap_or_default())
}

pub fn run(app: &'static App) -> i32 {
    let tx = Texts::new(app);
    if let Some(source) = arg("--install") {
        return do_install(app, &source, &arg("--desktop").unwrap_or_default(), &arg("--data").unwrap_or_default(), &arg("--result").unwrap_or_default());
    }
    let exe_name = env::current_exe().ok().and_then(|p| p.file_name().map(|n| n.to_string_lossy().to_lowercase())).unwrap_or_default();
    if env::args().any(|a| a == "--uninstall") || exe_name.starts_with("uninstall") {
        if !win::is_admin() {
            if let Ok(exe) = env::current_exe() {
                let _ = win::run_elevated(&exe, &["--uninstall".to_string()], false, true);
            }
            return 0;
        }
        if !win::message_box(&tx.t("un_confirm"), &tx.t("title"), false, true) {
            return 0;
        }
        return do_uninstall(app, &tx);
    }

    let win = SetupWindow::new().expect("cannot create the window");
    let dark = palette::system_dark();
    let colors = palette::theme_colors(&palette::palette_for("color", "", Neutrals::Scope), Neutrals::Scope, dark);
    scope_common::apply_theme_colors!(win.global::<Theme>(), &colors);
    win.global::<Theme>().set_reduced(scope_common::reduced_motion());
    win.global::<T>().on_lookup(|text, _| text);
    win.set_window_title(tx.t("title").into());
    if let Ok(img) = slint::Image::load_from_svg_data(app.logo) {
        win.set_logo(img);
    }
    let ui = std::rc::Rc::new(Ui { win, tx, app, acts: Default::default(), found: Default::default(), target: Default::default() });
    UI.with(|u| *u.borrow_mut() = Some(ui.clone()));
    {
        let weak = std::rc::Rc::downgrade(&ui);
        ui.win.on_clicked(move |i| {
            if let Some(ui) = weak.upgrade() {
                ui.clicked(i as usize);
            }
        });
    }
    ui.search();
    if let Ok(path) = env::var("SETUP_SCREENSHOT") {
        let weak = std::rc::Rc::downgrade(&ui);
        slint::Timer::single_shot(std::time::Duration::from_millis(1500), move || {
            if let Some(ui) = weak.upgrade() {
                let _ = scope_common::snapshot(ui.win.window(), &path);
                let _ = slint::quit_event_loop();
            }
        });
    }
    ui.win.run().expect("event loop failed");
    UI.with(|u| *u.borrow_mut() = None);
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifests_name_the_apps() {
        assert_eq!(SPECSCOPE_MANIFEST[0].0, "SpecScope.exe");
        assert_eq!(SERVICESCOPE_MANIFEST.len(), 1);
        assert!(NLIGHTIN_MANIFEST.iter().any(|(p, _)| *p == "OpenRGB/OpenRGB.exe"));
        assert!(NLIGHTIN_MANIFEST.iter().all(|(_, h)| h.len() == 64));
    }
}
