//! Windows services: enumeration, security classification and control.
//! Shared by SpecScope (Services page) and ServiceScope.

use std::path::Path;
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

use windows_sys::Win32::System::Services::*;

use crate::win::{self, from_wide_ptr, wide};

/// One service, as the UI shows it.
#[derive(Clone, Debug, Default)]
pub struct Service {
    pub name: String,
    pub display: String,
    /// running | stopped | paused | start_pending | stop_pending | continue_pending | pause_pending
    pub status: String,
    /// automatic | manual | disabled | boot | system
    pub start: String,
    /// The account it runs as, or "—".
    pub account: String,
    pub binpath: String,
    pub description: String,
    /// System | Local Service | Network Service | Virtual Service | User Account | Unknown
    pub sec_label: String,
    /// 3 system, 2 service accounts, 1 user / other
    pub risk: i32,
    /// 0 when not running.
    pub pid: u32,
}

/// (label, risk) of a service account.
pub fn classify_account(username: &str) -> (&'static str, i32) {
    if username.is_empty() {
        return ("Unknown", 1);
    }
    let key = username.trim().to_lowercase();
    match key.as_str() {
        "localsystem" | "nt authority\\system" | ".\\localsystem" => ("System", 3),
        "nt authority\\localservice" => ("Local Service", 2),
        "nt authority\\networkservice" => ("Network Service", 2),
        _ if key.starts_with("nt service") => ("Virtual Service", 2),
        _ => ("User Account", 1),
    }
}

fn is_abs(p: &str) -> bool {
    p.starts_with('\\') || p.starts_with('/') || (p.len() >= 3 && p.as_bytes()[1] == b':' && matches!(p.as_bytes()[2], b'\\' | b'/'))
}

/// The program file of an ImagePath: quotes, arguments, %SystemRoot%, the NT prefixes
/// ("\??\", "\SystemRoot\") and driver paths relative to the Windows folder
/// ("system32\drivers\x.sys") resolved to a normal absolute path.
pub fn exe_from_binpath(binpath: &str) -> String {
    if binpath.is_empty() {
        return String::new();
    }
    let bp = binpath.trim();
    let mut path = if let Some(rest) = bp.strip_prefix('"') {
        match rest.find('"') {
            Some(end) => rest[..end].to_string(),
            None => rest.to_string(),
        }
    } else {
        let low = bp.to_lowercase();
        let found = [low.find(".exe"), low.find(".sys")].into_iter().flatten().min();
        match found {
            Some(i) => bp[..i + 4].to_string(),
            None => bp.split(' ').next().unwrap_or("").to_string(),
        }
    };
    path = win::expand_vars(&path);
    let windir = win::windows_dir();
    if let Some(rest) = path.strip_prefix("\\??\\") {
        path = rest.to_string();
    }
    if path.to_lowercase().starts_with("\\systemroot\\") {
        path = format!("{}\\{}", windir, &path[12..]);
    } else if !path.is_empty() && !is_abs(&path) && path.to_lowercase().starts_with("system32\\") {
        path = format!("{windir}\\{path}");
    }
    if path.is_empty() { String::new() } else { win::normpath(&path) }
}

/// Files inside the Windows folder (svchost.exe, drivers, ...): never offered for
/// deletion — many services share them and Windows won't boot without them.
pub fn protected_file(path: &str) -> bool {
    let windir = win::abspath(&win::windows_dir()).to_lowercase();
    let full = win::abspath(path).to_lowercase();
    full == windir || full.starts_with(&format!("{}\\", windir.trim_end_matches('\\')))
}

fn state_name(state: u32) -> &'static str {
    match state {
        SERVICE_RUNNING => "running",
        SERVICE_STOPPED => "stopped",
        SERVICE_PAUSED => "paused",
        SERVICE_START_PENDING => "start_pending",
        SERVICE_STOP_PENDING => "stop_pending",
        SERVICE_CONTINUE_PENDING => "continue_pending",
        SERVICE_PAUSE_PENDING => "pause_pending",
        _ => "",
    }
}

fn start_name(start: u32) -> &'static str {
    match start {
        SERVICE_AUTO_START => "automatic",
        SERVICE_DEMAND_START => "manual",
        SERVICE_DISABLED => "disabled",
        SERVICE_BOOT_START => "boot",
        SERVICE_SYSTEM_START => "system",
        _ => "",
    }
}

struct Handle(SC_HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CloseServiceHandle(self.0) };
        }
    }
}

fn manager(access: u32) -> Option<Handle> {
    let h = unsafe { OpenSCManagerW(null(), null(), access) };
    if h.is_null() { None } else { Some(Handle(h)) }
}

/// (start type, binary path, account) from QueryServiceConfigW.
fn config(svc: &Handle) -> Option<(String, String, String)> {
    let mut need = 0u32;
    unsafe { QueryServiceConfigW(svc.0, null_mut(), 0, &mut need) };
    if need == 0 {
        return None;
    }
    let mut buf = vec![0u64; (need as usize).div_ceil(8)];
    if unsafe { QueryServiceConfigW(svc.0, buf.as_mut_ptr() as *mut QUERY_SERVICE_CONFIGW, need, &mut need) } == 0 {
        return None;
    }
    let cfg = unsafe { &*(buf.as_ptr() as *const QUERY_SERVICE_CONFIGW) };
    unsafe {
        Some((
            start_name(cfg.dwStartType).to_string(),
            from_wide_ptr(cfg.lpBinaryPathName),
            from_wide_ptr(cfg.lpServiceStartName),
        ))
    }
}

fn description(svc: &Handle) -> String {
    let mut need = 0u32;
    unsafe { QueryServiceConfig2W(svc.0, SERVICE_CONFIG_DESCRIPTION, null_mut(), 0, &mut need) };
    if need == 0 {
        return String::new();
    }
    let mut buf = vec![0u64; (need as usize).div_ceil(8)];
    if unsafe { QueryServiceConfig2W(svc.0, SERVICE_CONFIG_DESCRIPTION, buf.as_mut_ptr() as *mut u8, need, &mut need) } == 0 {
        return String::new();
    }
    let d = unsafe { &*(buf.as_ptr() as *const SERVICE_DESCRIPTIONW) };
    unsafe { from_wide_ptr(d.lpDescription) }
}

/// Every Win32 service (not drivers), sorted by display name.
pub fn load_services() -> Vec<Service> {
    let Some(scm) = manager(SC_MANAGER_ENUMERATE_SERVICE | SC_MANAGER_CONNECT) else { return Vec::new() };
    let mut out = Vec::new();
    let mut resume = 0u32;
    loop {
        let mut need = 0u32;
        let mut count = 0u32;
        let r = unsafe {
            EnumServicesStatusExW(scm.0, SC_ENUM_PROCESS_INFO, SERVICE_WIN32, SERVICE_STATE_ALL, null_mut(), 0, &mut need, &mut count, &mut resume, null())
        };
        if r != 0 || need == 0 {
            break;
        }
        let mut buf = vec![0u64; (need as usize).div_ceil(8)];
        let ok = unsafe {
            EnumServicesStatusExW(
                scm.0,
                SC_ENUM_PROCESS_INFO,
                SERVICE_WIN32,
                SERVICE_STATE_ALL,
                buf.as_mut_ptr() as *mut u8,
                need,
                &mut need,
                &mut count,
                &mut resume,
                null(),
            )
        };
        let items = unsafe { std::slice::from_raw_parts(buf.as_ptr() as *const ENUM_SERVICE_STATUS_PROCESSW, count as usize) };
        for item in items {
            let name = unsafe { from_wide_ptr(item.lpServiceName) };
            let display = unsafe { from_wide_ptr(item.lpDisplayName) };
            let st = item.ServiceStatusProcess;
            let mut svc = Service {
                display: if display.is_empty() { name.clone() } else { display },
                status: state_name(st.dwCurrentState).to_string(),
                pid: st.dwProcessId,
                name,
                ..Default::default()
            };
            let w = wide(&svc.name);
            let h = Handle(unsafe { OpenServiceW(scm.0, w.as_ptr(), SERVICE_QUERY_CONFIG) });
            let mut account = String::new();
            if !h.0.is_null() {
                if let Some((start, bin, acc)) = config(&h) {
                    svc.start = start;
                    svc.binpath = bin;
                    account = acc;
                }
                svc.description = description(&h);
            }
            let (label, risk) = classify_account(&account);
            svc.sec_label = label.to_string();
            svc.risk = risk;
            svc.account = if account.is_empty() { "—".to_string() } else { account };
            out.push(svc);
        }
        if ok != 0 {
            break; // all returned; otherwise ERROR_MORE_DATA: go on from `resume`
        }
    }
    out.sort_by_key(|s| s.display.to_lowercase());
    out
}

/// The current state name of a service, or None when it doesn't exist (any more).
pub fn service_status(name: &str) -> Option<String> {
    let scm = manager(SC_MANAGER_CONNECT)?;
    let w = wide(name);
    let h = Handle(unsafe { OpenServiceW(scm.0, w.as_ptr(), SERVICE_QUERY_STATUS) });
    if h.0.is_null() {
        return None;
    }
    let mut st: SERVICE_STATUS_PROCESS = unsafe { std::mem::zeroed() };
    let mut need = 0u32;
    let ok = unsafe {
        QueryServiceStatusEx(h.0, SC_STATUS_PROCESS_INFO, &mut st as *mut _ as *mut u8, std::mem::size_of::<SERVICE_STATUS_PROCESS>() as u32, &mut need)
    };
    if ok == 0 { None } else { Some(state_name(st.dwCurrentState).to_string()) }
}

/// `sc <args>`: (ok, output). sc prints in the console (OEM) code page.
pub fn run_sc(args: &[&str]) -> (bool, String) {
    let (ok, out, err) = win::run_tool("sc", args);
    let text = if !out.trim().is_empty() { out } else { err };
    (ok, text.trim().to_string())
}

/// Stop a service and wait until it has stopped: `sc stop` only asks, and the program
/// file stays locked while the service shuts down. A stopped service counts as success.
pub fn stop_service(name: &str, timeout: Duration) -> (bool, String) {
    if service_status(name).as_deref() == Some("stopped") {
        return (true, String::new());
    }
    let (ok, out) = run_sc(&["stop", name]);
    if !ok && !out.contains("1062") {
        // 1062: the service has not been started
        return (false, out);
    }
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        match service_status(name) {
            Some(s) if s == "stopped" => return (true, String::new()),
            None => return (true, String::new()), // gone already
            _ => std::thread::sleep(Duration::from_millis(300)),
        }
    }
    (false, if out.is_empty() { format!("{name}: still stopping after {} s", timeout.as_secs()) } else { out })
}

/// Show a file in Explorer (or open its folder). (ok, error)
pub fn reveal_in_explorer(path: &str) -> (bool, String) {
    let path = win::normpath(&win::expand_vars(path));
    let p = Path::new(&path);
    if p.is_file() {
        // One argument: a crafted file name can't inject extra explorer arguments.
        match std::process::Command::new("explorer").arg(format!("/select,{path}")).spawn() {
            Ok(_) => (true, String::new()),
            Err(e) => (false, e.to_string()),
        }
    } else if p.parent().is_some_and(|d| d.is_dir()) {
        let dir = p.parent().unwrap().to_string_lossy().into_owned();
        (win::shell_open(&dir), String::new())
    } else {
        (false, path)
    }
}

/// Move a file to the Recycle Bin. (ok, message)
pub fn recycle(path: &str) -> (bool, String) {
    use windows_sys::Win32::UI::Shell::{SHFileOperationW, FO_DELETE, SHFILEOPSTRUCTW};
    let full = win::abspath(path);
    let mut from: Vec<u16> = full.encode_utf16().collect();
    from.extend([0, 0]); // double-NUL-terminated list
    let mut op: SHFILEOPSTRUCTW = unsafe { std::mem::zeroed() };
    op.wFunc = FO_DELETE;
    op.pFrom = from.as_ptr();
    // FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI
    op.fFlags = (0x0040 | 0x0010 | 0x0004 | 0x0400) as _;
    let code = unsafe { SHFileOperationW(&mut op) };
    let still = std::fs::symlink_metadata(path).is_ok();
    if code != 0 || op.fAnyOperationsAborted != 0 || still {
        return (false, format!("{path}: Recycle Bin error 0x{:X}", code));
    }
    (true, "Moved to the Recycle Bin".into())
}

/// Save the service's registry key under %LOCALAPPDATA%\<app>\service-backups:
/// `reg import` brings a deleted service back. (ok, message)
pub fn backup_service(name: &str, app: &str) -> (bool, String) {
    let folder = crate::settings::data_dir(app).join("service-backups");
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
    let safe: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || "_.-".contains(c) { c } else { '_' }).collect();
    let path = folder.join(format!("{safe}-{stamp}.reg"));
    if let Err(e) = std::fs::create_dir_all(&folder) {
        return (false, e.to_string());
    }
    let key = format!(r"HKLM\SYSTEM\CurrentControlSet\Services\{name}");
    let p = path.to_string_lossy().into_owned();
    let (ok, out, err) = win::run_tool("reg", &["export", &key, &p, "/y"]);
    (ok, if err.trim().is_empty() { out.trim().to_string() } else { err.trim().to_string() })
}

/// Recycle a file unless it is a Windows system file. (ok, message)
pub fn delete_file(path: &str) -> (bool, String) {
    if protected_file(path) {
        return (false, format!("{path}: a Windows system file"));
    }
    recycle(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binpaths() {
        let w = win::windows_dir();
        assert_eq!(exe_from_binpath(r#""C:\Program Files\App\svc.exe" -k run"#), r"C:\Program Files\App\svc.exe");
        assert_eq!(exe_from_binpath(r"C:\Windows\system32\svchost.exe -k netsvcs -p"), r"C:\Windows\system32\svchost.exe");
        assert_eq!(exe_from_binpath(r"\SystemRoot\System32\drivers\x.sys"), format!(r"{w}\System32\drivers\x.sys"));
        assert_eq!(exe_from_binpath(r"System32\drivers\y.sys"), format!(r"{w}\System32\drivers\y.sys"));
        assert_eq!(exe_from_binpath(r"\??\C:\Tools\z.sys"), r"C:\Tools\z.sys");
        assert_eq!(exe_from_binpath(""), "");
    }

    #[test]
    fn protection() {
        let w = win::windows_dir();
        assert!(protected_file(&format!(r"{w}\System32\svchost.exe")));
        assert!(!protected_file(r"C:\Program Files\App\svc.exe"));
        assert!(!protected_file(&format!("{w}Old\\x.exe")));
    }

    #[test]
    fn accounts() {
        assert_eq!(classify_account("LocalSystem"), ("System", 3));
        assert_eq!(classify_account("NT AUTHORITY\\LocalService"), ("Local Service", 2));
        assert_eq!(classify_account("NT SERVICE\\x"), ("Virtual Service", 2));
        assert_eq!(classify_account(".\\bob"), ("User Account", 1));
        assert_eq!(classify_account(""), ("Unknown", 1));
    }
}
