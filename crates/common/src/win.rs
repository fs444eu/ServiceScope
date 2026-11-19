//! Small Win32 helpers shared by the apps and the installer.

use std::ffi::{OsStr, OsString};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{CloseHandle, GetLastError};
use windows_sys::Win32::Globalization::{GetUserDefaultUILanguage, LCIDToLocaleName, MultiByteToWideChar, CP_OEMCP};
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject, INFINITE};
use windows_sys::Win32::UI::Shell::{
    IsUserAnAdmin, SHGetKnownFolderPath, ShellExecuteExW, ShellExecuteW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    MessageBoxW, MB_ICONERROR, MB_ICONINFORMATION, MB_ICONQUESTION, MB_YESNO, SW_HIDE, SW_SHOWNORMAL,
};
use windows_sys::core::GUID;

/// CREATE_NO_WINDOW: console tools (sc, reg, powershell) run without a flashing window.
pub const NO_WINDOW: u32 = 0x0800_0000;
pub const ERROR_CANCELLED: u32 = 1223;

/// NUL-terminated UTF-16.
pub fn wide(s: impl AsRef<OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain(std::iter::once(0)).collect()
}

/// UTF-16 pointer -> String (up to the NUL).
///
/// # Safety
/// `p` must point at a NUL-terminated UTF-16 string or be null.
pub unsafe fn from_wide_ptr(p: *const u16) -> String {
    if p.is_null() {
        return String::new();
    }
    let mut n = 0;
    while unsafe { *p.add(n) } != 0 {
        n += 1;
    }
    String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(p, n) })
}

/// UTF-16 buffer -> String (up to the first NUL).
pub fn from_wide(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    OsString::from_wide(&buf[..end]).to_string_lossy().into_owned()
}

pub fn is_admin() -> bool {
    unsafe { IsUserAnAdmin() != 0 }
}

/// Windows display language as a BCP-47 code, e.g. "ru-RU".
pub fn ui_language() -> String {
    let mut buf = [0u16; 85];
    let n = unsafe { LCIDToLocaleName(GetUserDefaultUILanguage() as u32, buf.as_mut_ptr(), 85, 0) };
    if n > 0 {
        return from_wide(&buf);
    }
    std::env::var("LANG").ok().map(|l| l.split('.').next().unwrap_or("en").replace('_', "-")).unwrap_or_else(|| "en".into())
}

/// A message box. `yes_no` returns true for "Yes".
pub fn message_box(text: &str, title: &str, error: bool, yes_no: bool) -> bool {
    let mut flags = if error { MB_ICONERROR } else { MB_ICONINFORMATION };
    if yes_no {
        flags = MB_YESNO | MB_ICONQUESTION;
    }
    let text = wide(text);
    let title = wide(title);
    unsafe { MessageBoxW(null_mut(), text.as_ptr(), title.as_ptr(), flags) == 6 }
}

pub const FOLDERID_DOWNLOADS: u128 = 0x374DE290_123F_4565_9164_39C4925E467B;
pub const FOLDERID_PROGRAM_FILES: u128 = 0x905e63b6_c1bf_494e_b29c_65b732d3d21a;
pub const FOLDERID_DESKTOP: u128 = 0xB4BFCC3A_DB2C_424C_B029_7FE99A87C641;
pub const FOLDERID_COMMON_PROGRAMS: u128 = 0x0139D44E_6AFE_49F2_8690_3DAFCAE6FFB8;
pub const FOLDERID_LOCAL_APP_DATA: u128 = 0xF1B32785_6FBA_4FCF_9D55_7B8E7F157091;

/// SHGetKnownFolderPath — the real location, even if the user moved it.
pub fn known_folder(id: u128) -> std::io::Result<PathBuf> {
    let guid = GUID::from_u128(id);
    let mut out: *mut u16 = null_mut();
    let hr = unsafe { SHGetKnownFolderPath(&guid, 0, null_mut(), &mut out) };
    if hr != 0 {
        if !out.is_null() {
            unsafe { CoTaskMemFree(out as _) };
        }
        return Err(std::io::Error::other(format!("SHGetKnownFolderPath failed: 0x{:08X}", hr as u32)));
    }
    let path = unsafe { from_wide_ptr(out) };
    unsafe { CoTaskMemFree(out as _) };
    Ok(PathBuf::from(path))
}

/// Raw version resource of a file, or None.
fn version_data(path: &Path) -> Option<Vec<u8>> {
    use windows_sys::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW};
    let w = wide(path);
    let size = unsafe { GetFileVersionInfoSizeW(w.as_ptr(), null_mut()) };
    if size == 0 {
        return None;
    }
    let mut data = vec![0u8; size as usize];
    if unsafe { GetFileVersionInfoW(w.as_ptr(), 0, size, data.as_mut_ptr() as _) } == 0 {
        return None;
    }
    Some(data)
}

/// FileVersion of a DLL / EXE as "a.b.c.d" from the fixed version block, or "".
pub fn file_version(path: &Path) -> String {
    use windows_sys::Win32::Storage::FileSystem::{VerQueryValueW, VS_FIXEDFILEINFO};
    let Some(data) = version_data(path) else { return String::new() };
    let mut ptr: *mut core::ffi::c_void = null_mut();
    let mut len = 0u32;
    let root = wide("\\");
    if unsafe { VerQueryValueW(data.as_ptr() as _, root.as_ptr(), &mut ptr, &mut len) } == 0 || ptr.is_null() {
        return String::new();
    }
    let info = unsafe { &*(ptr as *const VS_FIXEDFILEINFO) };
    let (ms, ls) = (info.dwFileVersionMS, info.dwFileVersionLS);
    format!("{}.{}.{}.{}", ms >> 16, ms & 0xFFFF, ls >> 16, ls & 0xFFFF)
}

/// (ProductName, FileVersion) strings of an EXE's version resource.
pub fn file_version_info(path: &Path) -> (Option<String>, Option<String>) {
    use windows_sys::Win32::Storage::FileSystem::VerQueryValueW;
    let Some(data) = version_data(path) else { return (None, None) };
    let mut ptr: *mut core::ffi::c_void = null_mut();
    let mut len = 0u32;
    let q = wide(r"\VarFileInfo\Translation");
    if unsafe { VerQueryValueW(data.as_ptr() as _, q.as_ptr(), &mut ptr, &mut len) } == 0 || len < 4 {
        return (None, None);
    }
    let pair = unsafe { std::slice::from_raw_parts(ptr as *const u16, 2) };
    let base = format!(r"\StringFileInfo\{:04x}{:04x}", pair[0], pair[1]);
    let query = |name: &str| {
        let q = wide(format!(r"{base}\{name}"));
        let mut p: *mut core::ffi::c_void = null_mut();
        let mut n = 0u32;
        if unsafe { VerQueryValueW(data.as_ptr() as _, q.as_ptr(), &mut p, &mut n) } != 0 && n > 0 {
            let s = unsafe { std::slice::from_raw_parts(p as *const u16, n as usize) };
            Some(from_wide(s))
        } else {
            None
        }
    };
    (query("ProductName"), query("FileVersion"))
}

/// Open a file, folder or URL with its default program.
pub fn shell_open(target: &str) -> bool {
    let verb = wide("open");
    let file = wide(target);
    let r = unsafe { ShellExecuteW(null_mut(), verb.as_ptr(), file.as_ptr(), null(), null(), SW_SHOWNORMAL) };
    r as isize > 32
}

/// Text written in the console (OEM) code page, e.g. cp866 on Russian Windows.
pub fn oem_decode(bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return String::new();
    }
    let n = unsafe { MultiByteToWideChar(CP_OEMCP, 0, bytes.as_ptr(), bytes.len() as i32, null_mut(), 0) };
    if n <= 0 {
        return String::from_utf8_lossy(bytes).into_owned();
    }
    let mut buf = vec![0u16; n as usize];
    unsafe { MultiByteToWideChar(CP_OEMCP, 0, bytes.as_ptr(), bytes.len() as i32, buf.as_mut_ptr(), n) };
    String::from_utf16_lossy(&buf)
}

/// Run a console tool without a window. (exit code == 0, stdout or stderr in the OEM code page)
pub fn run_tool(program: &str, args: &[&str]) -> (bool, String, String) {
    match Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .creation_flags(NO_WINDOW)
        .output()
    {
        Ok(out) => (out.status.success(), oem_decode(&out.stdout), oem_decode(&out.stderr)),
        Err(e) => (false, String::new(), e.to_string()),
    }
}

fn b64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let n = match chunk.len() {
            3 => (chunk[0] as u32) << 16 | (chunk[1] as u32) << 8 | chunk[2] as u32,
            2 => (chunk[0] as u32) << 16 | (chunk[1] as u32) << 8,
            _ => (chunk[0] as u32) << 16,
        };
        out.push(T[(n >> 18 & 63) as usize] as char);
        out.push(T[(n >> 12 & 63) as usize] as char);
        out.push(if chunk.len() > 1 { T[(n >> 6 & 63) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { T[(n & 63) as usize] as char } else { '=' });
    }
    out
}

/// Run a PowerShell script (-EncodedCommand, no profile, no window); stdout as UTF-8.
/// The script should set [Console]::OutputEncoding to UTF-8. Killed after `timeout`.
pub fn powershell(script: &str, timeout: std::time::Duration) -> String {
    let utf16: Vec<u8> = script.encode_utf16().flat_map(|c| c.to_le_bytes()).collect();
    let child = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-EncodedCommand", &b64(&utf16)])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(NO_WINDOW)
        .spawn();
    let Ok(mut child) = child else { return String::new() };
    let stdout = child.stdout.take();
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut s) = stdout {
            let _ = std::io::Read::read_to_end(&mut s, &mut buf);
        }
        buf
    });
    let deadline = std::time::Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if std::time::Instant::now() < deadline => std::thread::sleep(std::time::Duration::from_millis(30)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break;
            }
        }
    }
    let bytes = reader.join().unwrap_or_default();
    String::from_utf8_lossy(&bytes).trim().to_string()
}

/// Quote arguments the way Windows programs parse them (subprocess.list2cmdline).
pub fn list2cmdline(args: &[String]) -> String {
    let mut out = String::new();
    for (i, a) in args.iter().enumerate() {
        if i > 0 {
            out.push(' ');
        }
        let needs = a.is_empty() || a.contains([' ', '\t']);
        if needs {
            out.push('"');
        }
        let mut backslashes = 0;
        for c in a.chars() {
            match c {
                '\\' => {
                    backslashes += 1;
                }
                '"' => {
                    out.push_str(&"\\".repeat(backslashes * 2 + 1));
                    out.push('"');
                    backslashes = 0;
                }
                _ => {
                    out.push_str(&"\\".repeat(backslashes));
                    backslashes = 0;
                    out.push(c);
                }
            }
        }
        out.push_str(&"\\".repeat(if needs { backslashes * 2 } else { backslashes }));
        if needs {
            out.push('"');
        }
    }
    out
}

/// Why an elevated start failed.
#[derive(Debug)]
pub enum ElevateError {
    /// The user said no at the UAC prompt.
    Declined,
    Other(String),
}

impl std::fmt::Display for ElevateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ElevateError::Declined => write!(f, "declined"),
            ElevateError::Other(e) => write!(f, "{e}"),
        }
    }
}

/// Start `file` through the UAC prompt ("runas"). With `wait`, waits and returns the
/// exit code; otherwise returns 0 once it started.
pub fn run_elevated(file: &Path, args: &[String], wait: bool, show: bool) -> Result<u32, ElevateError> {
    let verb = wide("runas");
    let file_w = wide(file);
    let params = wide(list2cmdline(args));
    let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
    info.fMask = SEE_MASK_NOCLOSEPROCESS;
    info.lpVerb = verb.as_ptr();
    info.lpFile = file_w.as_ptr();
    info.lpParameters = params.as_ptr();
    info.nShow = if show { SW_SHOWNORMAL } else { SW_HIDE };
    if unsafe { ShellExecuteExW(&mut info) } == 0 {
        let err = unsafe { GetLastError() };
        return Err(if err == ERROR_CANCELLED {
            ElevateError::Declined
        } else {
            ElevateError::Other(std::io::Error::from_raw_os_error(err as i32).to_string())
        });
    }
    if info.hProcess.is_null() {
        return Ok(0);
    }
    let mut code = 0u32;
    if wait {
        unsafe {
            WaitForSingleObject(info.hProcess, INFINITE);
            GetExitCodeProcess(info.hProcess, &mut code);
        }
    }
    unsafe { CloseHandle(info.hProcess) };
    Ok(code)
}

/// Start this program again through the UAC prompt. False when it was declined.
pub fn restart_as_admin() -> bool {
    let Ok(exe) = std::env::current_exe() else { return false };
    let args: Vec<String> = std::env::args().skip(1).collect();
    run_elevated(&exe, &args, false, true).is_ok()
}

/// `%VAR%`, `$VAR` and `${VAR}` expanded like os.path.expandvars on Windows; unknown
/// variables stay as written.
pub fn expand_vars(path: &str) -> String {
    let chars: Vec<char> = path.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '%' {
            if let Some(end) = chars[i + 1..].iter().position(|&x| x == '%') {
                let name: String = chars[i + 1..i + 1 + end].iter().collect();
                if !name.is_empty() {
                    if let Ok(v) = std::env::var(&name) {
                        out.push_str(&v);
                        i += end + 2;
                        continue;
                    }
                }
                out.push('%');
                out.push_str(&name);
                out.push('%');
                i += end + 2;
                continue;
            }
        } else if c == '$' {
            if chars.get(i + 1) == Some(&'{') {
                if let Some(end) = chars[i + 2..].iter().position(|&x| x == '}') {
                    let name: String = chars[i + 2..i + 2 + end].iter().collect();
                    if let Ok(v) = std::env::var(&name) {
                        out.push_str(&v);
                    } else {
                        out.push_str(&format!("${{{name}}}"));
                    }
                    i += end + 3;
                    continue;
                }
            } else {
                let name: String = chars[i + 1..].iter().take_while(|c| c.is_alphanumeric() || **c == '_' || **c == '-').collect();
                if !name.is_empty() {
                    if let Ok(v) = std::env::var(&name) {
                        out.push_str(&v);
                    } else {
                        out.push('$');
                        out.push_str(&name);
                    }
                    i += 1 + name.chars().count();
                    continue;
                }
            }
        }
        out.push(c);
        i += 1;
    }
    out
}

/// ntpath.normpath: one separator kind, no "." parts, ".." resolved.
pub fn normpath(path: &str) -> String {
    if path.is_empty() {
        return ".".into();
    }
    let p = path.replace('/', "\\");
    let (prefix, rest) = if p.starts_with("\\\\") {
        // UNC: \\server\share
        let parts: Vec<&str> = p[2..].splitn(3, '\\').collect();
        if parts.len() >= 2 {
            let pre = format!("\\\\{}\\{}", parts[0], parts[1]);
            let rest = parts.get(2).copied().unwrap_or("").to_string();
            (pre, format!("\\{rest}"))
        } else {
            (String::new(), p.clone())
        }
    } else if p.len() >= 2 && p.as_bytes()[1] == b':' {
        (p[..2].to_string(), p[2..].to_string())
    } else {
        (String::new(), p.clone())
    };
    let absolute = rest.starts_with('\\');
    let mut parts: Vec<&str> = Vec::new();
    for part in rest.split('\\') {
        match part {
            "" | "." => {}
            ".." => {
                if parts.last().is_some_and(|l| *l != "..") {
                    parts.pop();
                } else if !absolute {
                    parts.push("..");
                }
            }
            x => parts.push(x),
        }
    }
    let body = parts.join("\\");
    let mut out = prefix;
    if absolute {
        out.push('\\');
    }
    out.push_str(&body);
    if out.is_empty() { ".".into() } else { out }
}

/// os.path.abspath on Windows: joined with the current folder when relative, normalised.
pub fn abspath(path: &str) -> String {
    let p = path.replace('/', "\\");
    let is_abs = p.starts_with("\\\\") || (p.len() >= 3 && p.as_bytes()[1] == b':' && p.as_bytes()[2] == b'\\');
    if is_abs {
        return normpath(&p);
    }
    let cwd = std::env::current_dir().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default();
    if p.starts_with('\\') {
        // rooted on the current drive
        return normpath(&format!("{}{}", cwd.get(..2).unwrap_or(""), p));
    }
    normpath(&format!("{cwd}\\{p}"))
}

/// The Windows folder (%SystemRoot%).
pub fn windows_dir() -> String {
    std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into())
}

/// Seconds since boot.
pub fn uptime_secs() -> f64 {
    unsafe { windows_sys::Win32::System::SystemInformation::GetTickCount64() as f64 / 1000.0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64() {
        assert_eq!(b64(b"Man"), "TWFu");
        assert_eq!(b64(b"Ma"), "TWE=");
        assert_eq!(b64(b"M"), "TQ==");
    }

    #[test]
    fn cmdline() {
        assert_eq!(list2cmdline(&["--install".into(), r"C:\Program Files\x.exe".into()]), r#"--install "C:\Program Files\x.exe""#);
        assert_eq!(list2cmdline(&[r#"a"b"#.into()]), r#"a\"b"#);
        assert_eq!(list2cmdline(&[r"C:\dir\".into(), "x y".into()]), r#"C:\dir\ "x y""#);
    }

    #[test]
    fn paths() {
        assert_eq!(normpath(r"C:\Windows\system32\..\System32\.\drivers\x.sys"), r"C:\Windows\System32\drivers\x.sys");
        assert_eq!(normpath("C:/a//b/"), r"C:\a\b");
        // SAFETY: the test owns this variable name.
        unsafe { std::env::set_var("SCOPE_TEST_VAR", r"C:\Win") };
        assert_eq!(expand_vars(r"%SCOPE_TEST_VAR%\x"), r"C:\Win\x");
        assert_eq!(expand_vars(r"%NO_SUCH_VAR_X%\x"), r"%NO_SUCH_VAR_X%\x");
    }
}
