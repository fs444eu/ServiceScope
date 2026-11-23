//! systemd services on Linux, with the same API (and Service fields) as services.rs,
//! so the Services page works unchanged.
//!
//! Mapping onto the Windows terms the UI shows:
//! * status: active -> running, activating -> start_pending, deactivating ->
//!   stop_pending, inactive / failed -> stopped;
//! * start: enabled -> automatic, masked -> disabled, anything else (disabled, static,
//!   indirect) -> manual;
//! * account: root (no User=) -> System, DynamicUser -> Virtual Service, other system
//!   users (UID < 1000) -> Local Service, people -> User Account.
//!
//! Root-only steps ask polkit (systemctl does that itself; files go through pkexec).

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use crate::win;

/// One service, as the UI shows it.
#[derive(Clone, Debug, Default)]
pub struct Service {
    pub name: String,
    pub display: String,
    /// running | stopped | paused | start_pending | stop_pending | continue_pending | pause_pending
    pub status: String,
    /// automatic | manual | disabled
    pub start: String,
    /// The account it runs as, or "—".
    pub account: String,
    /// The program file (ExecStart path).
    pub binpath: String,
    pub description: String,
    /// System | Local Service | Network Service | Virtual Service | User Account | Unknown
    pub sec_label: String,
    /// 3 system, 2 service accounts, 1 user / other
    pub risk: i32,
    /// 0 when not running.
    pub pid: u32,
    /// The unit file (for backups and deletion).
    pub unit_file: String,
}

/// UIDs of /etc/passwd users.
fn uids() -> HashMap<String, u32> {
    std::fs::read_to_string("/etc/passwd")
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split(':').collect();
            Some((f.first()?.to_string(), f.get(2)?.parse().ok()?))
        })
        .collect()
}

/// (label, risk) of a service account.
pub fn classify_account(user: &str, dynamic: bool, uids: &HashMap<String, u32>) -> (&'static str, i32) {
    if dynamic {
        return ("Virtual Service", 2);
    }
    if user.is_empty() || user == "root" || user == "0" {
        return ("System", 3);
    }
    let uid = uids.get(user).copied().or_else(|| user.parse().ok());
    match uid {
        Some(u) if u >= 1000 && u != 65534 => ("User Account", 1),
        Some(_) => ("Local Service", 2),
        None => ("Unknown", 1),
    }
}

/// The program file of a service. On Linux `binpath` already is that path.
pub fn exe_from_binpath(binpath: &str) -> String {
    let p = binpath.trim();
    if p.starts_with('/') { p.to_string() } else { String::new() }
}

/// System files: never offered for deletion (packages own them).
pub fn protected_file(path: &str) -> bool {
    let p = Path::new(path);
    let p = p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    let s = p.to_string_lossy();
    if s.starts_with("/usr/local/") {
        return false;
    }
    ["/usr/", "/bin/", "/sbin/", "/lib/", "/lib64/", "/boot/", "/etc/", "/proc/", "/sys/", "/dev/"].iter().any(|d| s.starts_with(d))
}

/// "{ path=/usr/bin/x ; argv[]=... }" -> "/usr/bin/x"
fn exec_path(exec: &str) -> String {
    exec.split("path=").nth(1).map(|r| r.split([' ', ';']).next().unwrap_or("").to_string()).unwrap_or_default()
}

fn status_of(active: &str) -> &'static str {
    match active {
        "active" | "reloading" | "refreshing" => "running",
        "activating" => "start_pending",
        "deactivating" => "stop_pending",
        _ => "stopped",
    }
}

fn start_of(file_state: &str) -> &'static str {
    match file_state {
        "enabled" | "enabled-runtime" | "alias" => "automatic",
        "masked" | "masked-runtime" => "disabled",
        _ => "manual",
    }
}

/// Parse `systemctl show` blocks into services.
fn parse_show(text: &str, uids: &HashMap<String, u32>) -> Vec<Service> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for block in text.split("\n\n") {
        let p: HashMap<&str, &str> = block.lines().filter_map(|l| l.split_once('=')).collect();
        let id = p.get("Id").copied().unwrap_or("");
        if id.is_empty() || p.get("LoadState") == Some(&"not-found") || !seen.insert(id.to_string()) {
            continue;
        }
        let user = p.get("User").copied().unwrap_or("");
        let dynamic = p.get("DynamicUser") == Some(&"yes");
        let (label, risk) = classify_account(user, dynamic, uids);
        let name = id.trim_end_matches(".service").to_string();
        let description = p.get("Description").copied().unwrap_or("").to_string();
        out.push(Service {
            display: if description.is_empty() { name.clone() } else { description.clone() },
            name,
            status: status_of(p.get("ActiveState").copied().unwrap_or("")).into(),
            start: start_of(p.get("UnitFileState").copied().unwrap_or("")).into(),
            account: if dynamic { "DynamicUser".into() } else if user.is_empty() { "root".into() } else { user.to_string() },
            binpath: exec_path(p.get("ExecStart").copied().unwrap_or("")),
            description,
            sec_label: label.into(),
            risk,
            pid: p.get("MainPID").and_then(|v| v.parse().ok()).unwrap_or(0),
            unit_file: p.get("FragmentPath").copied().unwrap_or("").to_string(),
        });
    }
    out.sort_by(|a, b| b.risk.cmp(&a.risk).then(a.display.to_lowercase().cmp(&b.display.to_lowercase())));
    out
}

/// Every system service unit (installed or loaded), sorted by risk, then name.
pub fn load_services() -> Vec<Service> {
    let mut names: Vec<String> = Vec::new();
    for args in [
        ["list-unit-files", "--type=service", "--no-legend", "--plain"].as_slice(),
        ["list-units", "--all", "--type=service", "--no-legend", "--plain"].as_slice(),
    ] {
        for line in win::output("systemctl", args).lines() {
            if let Some(n) = line.split_whitespace().next() {
                // templates ("getty@.service") are not services by themselves
                if n.ends_with(".service") && !n.ends_with("@.service") {
                    names.push(n.to_string());
                }
            }
        }
    }
    names.sort();
    names.dedup();
    if names.is_empty() {
        return Vec::new();
    }
    let mut args: Vec<&str> = vec!["show", "-p", "Id,Description,LoadState,ActiveState,UnitFileState,User,DynamicUser,MainPID,ExecStart,FragmentPath", "--"];
    args.extend(names.iter().map(|s| s.as_str()));
    parse_show(&win::output("systemctl", &args), &uids())
}

/// "running" / "stopped" / ... of one service, None when it doesn't exist.
pub fn service_status(name: &str) -> Option<String> {
    let out = win::output("systemctl", &["show", "-p", "ActiveState,LoadState", "--", &unit(name)]);
    if out.contains("LoadState=not-found") {
        return None;
    }
    let active = out.lines().find_map(|l| l.strip_prefix("ActiveState=")).unwrap_or("");
    Some(status_of(active).into())
}

fn unit(name: &str) -> String {
    if name.ends_with(".service") { name.to_string() } else { format!("{name}.service") }
}

fn run(program: &str, args: &[&str]) -> (bool, String) {
    let (ok, out, err) = win::run_tool(program, args);
    let msg = if err.trim().is_empty() { out } else { err };
    (ok, msg.trim().to_string())
}

/// The Windows `sc` verbs the UI uses: start | stop | delete.
/// delete: stop + disable; a unit file in /etc (installed by hand) is removed, a
/// package's unit is masked instead (it comes back with `systemctl unmask`).
pub fn run_sc(args: &[&str]) -> (bool, String) {
    let (verb, name) = match args {
        [v, n, ..] => (*v, unit(n)),
        _ => return (false, "bad arguments".into()),
    };
    match verb {
        "start" | "stop" => run("systemctl", &[verb, "--", &name]),
        "delete" => {
            let file = win::output("systemctl", &["show", "-p", "FragmentPath", "--value", "--", &name]).trim().to_string();
            let by_hand = file.starts_with("/etc/systemd/system/");
            let script = if by_hand {
                "systemctl disable --now -- \"$1\" && rm -f -- \"$2\" && systemctl daemon-reload"
            } else {
                "systemctl disable --now -- \"$1\"; systemctl mask -- \"$1\""
            };
            run("pkexec", &["/bin/sh", "-c", script, "sh", &name, &file])
        }
        other => (false, format!("{other}: not supported")),
    }
}

/// Stop a service and wait until it has stopped. Already stopped counts as success.
pub fn stop_service(name: &str, timeout: Duration) -> (bool, String) {
    match service_status(name).as_deref() {
        None | Some("stopped") => return (true, String::new()),
        _ => {}
    }
    let (ok, out) = run_sc(&["stop", name]);
    if !ok {
        return (false, out);
    }
    let deadline = std::time::Instant::now() + timeout;
    while std::time::Instant::now() < deadline {
        match service_status(name).as_deref() {
            None | Some("stopped") => return (true, String::new()),
            _ => std::thread::sleep(Duration::from_millis(300)),
        }
    }
    (false, format!("{name}: still stopping after {} s", timeout.as_secs()))
}

/// Show the file in the file manager (FileManager1 over D-Bus, else open its folder).
pub fn reveal_in_explorer(path: &str) -> (bool, String) {
    let p = Path::new(path);
    if p.exists() {
        let uri = format!("file://{}", path);
        let ok = Command::new("gdbus")
            .args(["call", "--session", "--dest", "org.freedesktop.FileManager1", "--object-path", "/org/freedesktop/FileManager1",
                   "--method", "org.freedesktop.FileManager1.ShowItems", &format!("['{}']", uri.replace('\'', "%27")), ""])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if ok {
            return (true, String::new());
        }
    }
    match p.parent().filter(|d| d.is_dir()) {
        Some(dir) if win::shell_open(&dir.to_string_lossy()) => (true, String::new()),
        _ => (false, path.to_string()),
    }
}

/// Move a file to the trash (gio, the freedesktop.org trash).
pub fn recycle(path: &str) -> (bool, String) {
    let (ok, out) = run("gio", &["trash", "--", path]);
    if ok && !Path::new(path).exists() { (true, "Moved to the trash".into()) } else { (false, if out.is_empty() { format!("{path}: trash error") } else { out }) }
}

/// Save the unit file (and drop-ins) so a deleted service can be put back.
pub fn backup_service(name: &str, app: &str) -> (bool, String) {
    let unit_name = unit(name);
    let text = win::output("systemctl", &["cat", "--", &unit_name]);
    if text.trim().is_empty() {
        return (false, format!("{unit_name}: no unit file"));
    }
    let folder = crate::settings::data_dir(app).join("service-backups");
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
    let safe: String = unit_name.chars().map(|c| if c.is_ascii_alphanumeric() || "_.-@".contains(c) { c } else { '_' }).collect();
    let path = folder.join(format!("{safe}-{stamp}.txt"));
    match std::fs::create_dir_all(&folder).and_then(|_| std::fs::write(&path, text)) {
        Ok(()) => (true, path.display().to_string()),
        Err(e) => (false, e.to_string()),
    }
}

pub fn delete_file(path: &str) -> (bool, String) {
    if protected_file(path) {
        return (false, format!("{path}: a system file"));
    }
    recycle(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn show_blocks() {
        let uids: HashMap<String, u32> = [("systemd-oom".to_string(), 970), ("ann".to_string(), 1000)].into();
        let text = "Id=bluetooth.service\nDescription=Bluetooth service\nLoadState=loaded\nActiveState=active\nUnitFileState=enabled\nMainPID=740\nExecStart={ path=/usr/lib/bluetooth/bluetoothd ; argv[]=/usr/lib/bluetooth/bluetoothd }\nUser=\nDynamicUser=no\n\n\
                    Id=systemd-oomd.service\nDescription=OOM\nLoadState=loaded\nActiveState=inactive\nUnitFileState=masked\nMainPID=0\nUser=systemd-oom\nDynamicUser=no\n\n\
                    Id=x.service\nLoadState=not-found\n";
        let s = parse_show(text, &uids);
        assert_eq!(s.len(), 2);
        assert_eq!((s[0].name.as_str(), s[0].status.as_str(), s[0].start.as_str(), s[0].risk), ("bluetooth", "running", "automatic", 3));
        assert_eq!(s[0].binpath, "/usr/lib/bluetooth/bluetoothd");
        assert_eq!((s[1].status.as_str(), s[1].start.as_str(), s[1].sec_label.as_str()), ("stopped", "disabled", "Local Service"));
        assert_eq!(classify_account("ann", false, &uids), ("User Account", 1));
    }

    #[test]
    fn protected() {
        assert!(protected_file("/usr/bin/sshd"));
        assert!(!protected_file("/opt/app/daemon"));
        assert!(!protected_file("/usr/local/bin/tool"));
    }
}
