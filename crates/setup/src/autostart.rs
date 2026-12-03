//! Turn the lighting on at Windows startup (autostart.py).
//!
//! A Task Scheduler task running as SYSTEM, like a service: at boot (before anyone
//! signs in), at sign-in and after waking from sleep / hibernation it runs
//! `NLightin.exe --apply --data <the user's settings folder>`, which starts OpenRGB,
//! sets every device to the last saved state and exits. A one-shot task instead of a
//! resident service: nothing stays in memory between runs. Runs queue up, so a wake
//! during a run still gets its own. Creating or removing it needs administrator rights.
//!
//! The installer creates the task. It runs as SYSTEM, so the EXE must sit in Program
//! Files: a copy in Downloads could be replaced by any program.

use std::path::{Path, PathBuf};

use scope_common::win;

pub const TASK: &str = "NLightin";

/// System log: Power-Troubleshooter event 1 = the PC woke from sleep or hibernation;
/// Kernel-Boot event 27 = any boot, also Fast Startup, which the boot trigger can miss.
const RESUME_QUERY: &str = "<QueryList><Query Id='0' Path='System'><Select Path='System'>\
*[System[(Provider[@Name='Microsoft-Windows-Power-Troubleshooter'] \
and EventID=1) or (Provider[@Name='Microsoft-Windows-Kernel-Boot'] \
and EventID=27)]]</Select></Query></QueryList>";

const TASK_XML: &str = r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo><Description>NLightin: restores the RGB lighting at startup, at sign-in and after sleep.</Description></RegistrationInfo>
  <Triggers>
    <BootTrigger><Enabled>true</Enabled><Delay>PT5S</Delay></BootTrigger>
    <LogonTrigger><Enabled>true</Enabled><Delay>PT5S</Delay></LogonTrigger>
    <EventTrigger><Enabled>true</Enabled><Delay>PT5S</Delay>
      <Subscription>{resume}</Subscription></EventTrigger>
  </Triggers>
  <Principals><Principal id="Author">
    <UserId>S-1-5-18</UserId><RunLevel>HighestAvailable</RunLevel>
  </Principal></Principals>
  <Settings>
    <MultipleInstancesPolicy>Queue</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <StartWhenAvailable>true</StartWhenAvailable>
    <ExecutionTimeLimit>PT5M</ExecutionTimeLimit>
    <Priority>5</Priority>
  </Settings>
  <Actions Context="Author"><Exec>
    <Command>{command}</Command><Arguments>{arguments}</Arguments><WorkingDirectory>{cwd}</WorkingDirectory>
  </Exec></Actions>
</Task>
"#;

#[derive(Debug)]
pub enum Error {
    /// An EXE outside Program Files can't become the SYSTEM task.
    NotInstalled(PathBuf),
    /// schtasks' message.
    Failed(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::NotInstalled(p) => write!(f, "not installed: {}", p.display()),
            Error::Failed(s) => f.write_str(s),
        }
    }
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// Inside %ProgramFiles%.
pub fn protected(path: &Path) -> bool {
    let Some(base) = std::env::var_os("ProgramFiles") else { return false };
    let base = win::normpath(&base.to_string_lossy()).to_lowercase() + "\\";
    win::normpath(&path.to_string_lossy()).to_lowercase().starts_with(&base)
}

/// The task's XML for `exe --apply --data <data_dir>`.
pub fn task_xml(exe: &Path, data_dir: &Path) -> String {
    let args = win::list2cmdline(&["--apply".into(), "--data".into(), data_dir.display().to_string()]);
    let cwd = exe.parent().map(|p| p.display().to_string()).unwrap_or_default();
    TASK_XML
        .replace("{resume}", &escape(RESUME_QUERY))
        .replace("{command}", &escape(&exe.display().to_string()))
        .replace("{arguments}", &escape(&args))
        .replace("{cwd}", &escape(&cwd))
}

fn schtasks(args: &[&str]) -> (bool, String) {
    let (ok, out, err) = win::run_tool("schtasks", args);
    (ok, if err.trim().is_empty() { out.trim().to_string() } else { err.trim().to_string() })
}

pub fn enabled() -> bool {
    schtasks(&["/Query", "/TN", TASK]).0
}

/// Create / replace the task for `exe` (the installer names the installed copy;
/// None = this EXE).
pub fn enable(data_dir: &Path, exe: Option<&Path>) -> Result<(), Error> {
    let exe = exe.map(Path::to_path_buf).or_else(|| std::env::current_exe().ok()).unwrap_or_default();
    if !protected(&exe) {
        return Err(Error::NotInstalled(exe));
    }
    let xml = task_xml(&exe, data_dir);
    let path = std::env::temp_dir().join(format!("nlightin-task-{}.xml", std::process::id()));
    // schtasks /XML wants UTF-16 (with the byte order mark)
    let mut bytes = vec![0xFF, 0xFE];
    bytes.extend(xml.encode_utf16().flat_map(|c| c.to_le_bytes()));
    std::fs::write(&path, bytes).map_err(|e| Error::Failed(e.to_string()))?;
    let p = path.display().to_string();
    let (ok, msg) = schtasks(&["/Create", "/TN", TASK, "/XML", &p, "/F"]);
    let _ = std::fs::remove_file(&path);
    if ok { Ok(()) } else { Err(Error::Failed(msg)) }
}

/// End a run in progress; nothing happens when there is none (the installer, before it
/// replaces the OpenRGB files a running task holds).
#[allow(dead_code)]
pub fn stop() {
    let _ = schtasks(&["/End", "/TN", TASK]);
}

pub fn disable() -> Result<(), Error> {
    if enabled() {
        let (ok, msg) = schtasks(&["/Delete", "/TN", TASK, "/F"]);
        if !ok {
            return Err(Error::Failed(msg));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xml_is_escaped_and_complete() {
        let xml = task_xml(Path::new(r"C:\Program Files\NLightin\NLightin.exe"), Path::new(r"C:\Users\A & B\AppData\Local\NLightin"));
        assert!(xml.contains(r"<Command>C:\Program Files\NLightin\NLightin.exe</Command>"));
        assert!(xml.contains(r#"<Arguments>--apply --data "C:\Users\A &amp; B\AppData\Local\NLightin"</Arguments>"#));
        assert!(xml.contains("&lt;QueryList&gt;"));
        assert!(xml.contains("<WorkingDirectory>C:\\Program Files\\NLightin</WorkingDirectory>"));
        assert!(!xml.contains('{'));
    }

    #[test]
    fn only_program_files_is_protected() {
        if let Some(pf) = std::env::var_os("ProgramFiles") {
            assert!(protected(&PathBuf::from(pf).join("NLightin").join("NLightin.exe")));
        }
        assert!(!protected(Path::new(r"C:\Users\x\Downloads\NLightin.exe")));
    }
}
