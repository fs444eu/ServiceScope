//! settings.json: read, repair, save — the same file and rules as the Python apps.
//!
//! * A missing file is a reset (even with a .bak beside it).
//! * An unreadable file is set aside as .bad, so the next save can't wipe what is
//!   left in it, and the last good copy (.bak) is used instead.
//! * Saving writes .tmp, copies the old file to .bak, then renames .tmp over it.

use serde::de::DeserializeOwned;
use serde_json::{Map, Value};
use std::fs;
use std::path::{Path, PathBuf};

/// What happened to a damaged settings file; the UI says it once.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Issue {
    /// Where the damaged file was put (path.bad), if it could be moved.
    pub bad: Option<PathBuf>,
    /// The .bak copy was used.
    pub restored: bool,
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(suffix);
    PathBuf::from(s)
}

fn parse(path: &Path) -> Result<Map<String, Value>, String> {
    let bytes = fs::read(path).map_err(|e| e.to_string())?;
    let text = String::from_utf8(bytes).map_err(|e| e.to_string())?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text); // Notepad may add a BOM
    match serde_json::from_str::<Value>(text).map_err(|e| e.to_string())? {
        Value::Object(map) => Ok(map),
        _ => Err("not a JSON object".into()),
    }
}

/// The settings object, or its last good copy when it is unreadable. `readonly`
/// (the SYSTEM startup task) never moves or writes anything.
pub fn read(path: &Path, readonly: bool) -> (Map<String, Value>, Option<Issue>) {
    if !path.exists() {
        return (Map::new(), None);
    }
    if let Ok(map) = parse(path) {
        return (map, None);
    }
    let mut issue = Issue::default();
    if !readonly {
        let bad = with_suffix(path, ".bad");
        if fs::rename(path, &bad).is_ok() {
            issue.bad = Some(bad);
        }
    }
    if let Ok(map) = parse(&with_suffix(path, ".bak")) {
        issue.restored = true;
        return (map, if readonly { None } else { Some(issue) });
    }
    (Map::new(), if readonly { None } else { Some(issue) })
}

/// Write settings: .tmp, previous file -> .bak, rename. Errors are ignored like the
/// Python apps do (a read-only profile must not break the UI).
pub fn save(path: &Path, value: &Value) {
    let _ = try_save(path, value);
}

pub fn try_save(path: &Path, value: &Value) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = with_suffix(path, ".tmp");
    let text = serde_json::to_string_pretty(value).map_err(std::io::Error::other)?;
    fs::write(&tmp, text)?;
    if path.is_file() {
        fs::copy(path, with_suffix(path, ".bak"))?;
    }
    fs::rename(&tmp, path)
}

/// `map[key]` as T, or `default` when it is missing or has another type.
pub fn take<T: DeserializeOwned>(map: &Map<String, Value>, key: &str, default: T) -> T {
    map.get(key).and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or(default)
}

/// %LOCALAPPDATA%\<app> (or the home folder).
#[cfg(windows)]
pub fn data_dir(app: &str) -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("USERPROFILE").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join(app)
}

/// $XDG_CONFIG_HOME/<app> (~/.config/<app>), the app name in lower case.
#[cfg(not(windows))]
pub fn data_dir(app: &str) -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join(app.to_lowercase())
}

/// The settings path: an env override (tests, self-test) or <data dir>\settings.json.
pub fn settings_path(env: &str, data_dir: &Path) -> PathBuf {
    std::env::var_os(env).map(PathBuf::from).unwrap_or_else(|| data_dir.join("settings.json"))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Dir(PathBuf);
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn temp() -> (Dir, PathBuf) {
        let dir = std::env::temp_dir().join(format!(
            "scope-settings-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        (Dir(dir), path)
    }

    #[test]
    fn missing_file_is_a_reset_even_with_a_backup() {
        let (_d, path) = temp();
        fs::write(with_suffix(&path, ".bak"), r#"{"mode": "light"}"#).unwrap();
        let (map, issue) = read(&path, false);
        assert!(map.is_empty());
        assert!(issue.is_none());
    }

    #[test]
    fn bom_is_accepted() {
        let (_d, path) = temp();
        fs::write(&path, "\u{feff}{\"mode\": \"light\"}").unwrap();
        let (map, issue) = read(&path, false);
        assert_eq!(map["mode"], "light");
        assert!(issue.is_none());
    }

    #[test]
    fn damaged_file_is_kept_and_the_backup_restored() {
        let (_d, path) = temp();
        fs::write(&path, r#"{"mode": "#).unwrap();
        fs::write(with_suffix(&path, ".bak"), r#"{"mode": "light"}"#).unwrap();
        let (map, issue) = read(&path, false);
        assert_eq!(map["mode"], "light");
        assert!(issue.unwrap().restored);
        assert_eq!(fs::read_to_string(with_suffix(&path, ".bad")).unwrap(), r#"{"mode": "#);
    }

    #[test]
    fn readonly_read_writes_nothing() {
        let (d, path) = temp();
        fs::write(&path, r#"{"mode": "#).unwrap();
        let (map, _) = read(&path, true);
        assert!(map.is_empty());
        let names: Vec<_> = fs::read_dir(&d.0).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(names, vec![std::ffi::OsString::from("settings.json")]);
    }

    #[test]
    fn save_keeps_the_previous_copy() {
        let (_d, path) = temp();
        save(&path, &serde_json::json!({"mode": "light"}));
        save(&path, &serde_json::json!({"mode": "dark"}));
        let bak: Value = serde_json::from_str(&fs::read_to_string(with_suffix(&path, ".bak")).unwrap()).unwrap();
        assert_eq!(bak["mode"], "light");
    }
}
