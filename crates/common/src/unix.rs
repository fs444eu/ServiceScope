//! Linux counterparts of win.rs: the same function names, so the apps call
//! `scope_common::win::is_admin()` and friends on every OS.

use std::process::{Command, Stdio};

/// Effective user is root (from /proc/self/status, no libc needed).
pub fn is_admin() -> bool {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| s.lines().find(|l| l.starts_with("Uid:")).map(|l| l.split_whitespace().nth(2) == Some("0")))
        .unwrap_or(false)
}

/// UI language as a BCP-47 code ("ru-UA") from LC_ALL / LC_MESSAGES / LANG.
pub fn ui_language() -> String {
    for var in ["LC_ALL", "LC_MESSAGES", "LANG", "LANGUAGE"] {
        if let Ok(v) = std::env::var(var) {
            let code = v.split([':', '.', '@']).next().unwrap_or("").replace('_', "-");
            if !code.is_empty() && code != "C" && code != "POSIX" {
                return code;
            }
        }
    }
    "en".into()
}

/// The logged-in user's account name.
pub fn user_name() -> String {
    std::env::var("USER").or_else(|_| std::env::var("LOGNAME")).unwrap_or_else(|_| "user".into())
}

/// A message for the user: a zenity / kdialog box when one is installed, else stderr.
/// With `yes_no`, returns the answer (true = Yes).
pub fn message_box(text: &str, title: &str, error: bool, yes_no: bool) -> bool {
    let kind = if yes_no { "--question" } else if error { "--error" } else { "--info" };
    if let Ok(st) = Command::new("zenity").args([kind, "--title", title, "--text", text]).stderr(Stdio::null()).status() {
        return st.success();
    }
    let kind = if yes_no { "--yesno" } else if error { "--error" } else { "--msgbox" };
    if let Ok(st) = Command::new("kdialog").args(["--title", title, kind, text]).status() {
        return st.success();
    }
    eprintln!("[{title}] {text}");
    !yes_no
}

/// Open a file, folder or URL with the desktop's default app.
pub fn shell_open(target: &str) -> bool {
    Command::new("xdg-open").arg(target).stdout(Stdio::null()).stderr(Stdio::null()).spawn().is_ok()
}

/// Run a program without a shell: (ok, stdout, stderr).
pub fn run_tool(program: &str, args: &[&str]) -> (bool, String, String) {
    match Command::new(program).args(args).stdin(Stdio::null()).output() {
        Ok(o) => (o.status.success(), String::from_utf8_lossy(&o.stdout).into_owned(), String::from_utf8_lossy(&o.stderr).into_owned()),
        Err(e) => (false, String::new(), e.to_string()),
    }
}

/// stdout of a program, or "" when it is missing or fails.
pub fn output(program: &str, args: &[&str]) -> String {
    let (ok, out, _) = run_tool(program, args);
    if ok { out } else { String::new() }
}

/// A GUI app can't simply restart as root on Wayland; root-only actions ask polkit
/// themselves (systemctl, pkexec). Always false.
pub fn restart_as_admin() -> bool {
    false
}

/// Seconds since boot (/proc/uptime).
pub fn uptime_secs() -> f64 {
    std::fs::read_to_string("/proc/uptime")
        .ok()
        .and_then(|s| s.split_whitespace().next().and_then(|v| v.parse().ok()))
        .unwrap_or(0.0)
}

/// "$HOME/x" and "~/x" expanded; other text unchanged.
pub fn expand_vars(path: &str) -> String {
    let home = std::env::var("HOME").unwrap_or_default();
    if let Some(rest) = path.strip_prefix("~/") {
        return format!("{home}/{rest}");
    }
    path.replace("$HOME", &home)
}
