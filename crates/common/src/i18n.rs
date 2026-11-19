//! UI language.
//!
//! Strings are written in English in the code (ServiceScope: by id) and looked up in
//! per-language tables exported from the Python apps (`lang/<code>.json`); missing
//! entries fall back to the "en" table when there is one, otherwise stay as written.
//! The language is "auto" (the Windows display language if there is a table for it,
//! otherwise English) or a code.

use std::collections::HashMap;
use std::sync::{OnceLock, RwLock};

type Table = HashMap<String, String>;

struct Tables {
    by_lang: HashMap<String, Table>,
    /// Lower-cased keys per language, for [`tr_ci`].
    lower: HashMap<String, Table>,
}

static TABLES: OnceLock<Tables> = OnceLock::new();
static LANG: RwLock<String> = RwLock::new(String::new());

/// Load the tables once: `[(code, json text)]`.
pub fn init(tables: &[(&str, &str)]) {
    let mut by_lang = HashMap::new();
    let mut lower = HashMap::new();
    for (code, json) in tables {
        let table: Table = serde_json::from_str(json).unwrap_or_else(|e| panic!("lang {code}: {e}"));
        lower.insert(code.to_string(), table.iter().map(|(k, v)| (k.to_lowercase(), v.clone())).collect());
        by_lang.insert(code.to_string(), table);
    }
    let _ = TABLES.set(Tables { by_lang, lower });
    if LANG.read().map(|l| l.is_empty()).unwrap_or(true) {
        *LANG.write().unwrap() = "en".into();
    }
}

fn tables() -> &'static Tables {
    TABLES.get().expect("i18n::init was not called")
}

/// Codes there is a table for, plus "en".
pub fn available(code: &str) -> bool {
    code == "en" || tables().by_lang.contains_key(code)
}

/// Pick the language from the setting ("auto" or a code) and the Windows UI language
/// ("ru-RU"). Returns the code in use.
pub fn set_language(setting: &str, system_code: &str) -> String {
    let code = if available(setting) {
        setting.to_string()
    } else {
        system_code.split('-').next().unwrap_or("").to_lowercase()
    };
    let lang = if available(&code) { code } else { "en".to_string() };
    *LANG.write().unwrap() = lang.clone();
    lang
}

/// The language in use.
pub fn lang() -> String {
    LANG.read().map(|l| if l.is_empty() { "en".to_string() } else { l.clone() }).unwrap_or_else(|_| "en".into())
}

/// Look `text` up in the given language.
pub fn lookup(text: &str, lang: &str) -> String {
    let t = tables();
    if let Some(v) = t.by_lang.get(lang).and_then(|table| table.get(text)) {
        return v.clone();
    }
    if let Some(v) = t.by_lang.get("en").and_then(|table| table.get(text)) {
        return v.clone();
    }
    text.to_string()
}

/// `text` in the current language.
pub fn tr(text: &str) -> String {
    lookup(text, &lang())
}

/// Case-insensitive lookup (OpenRGB mode names differ in case between drivers);
/// unknown names stay as they are.
pub fn tr_ci(text: &str) -> String {
    tables()
        .lower
        .get(&lang())
        .and_then(|t| t.get(&text.to_lowercase()))
        .cloned()
        .unwrap_or_else(|| text.to_string())
}

/// `text` in the current language with `{name}` / `{name:spec}` holes filled.
/// The values come formatted already, so a spec (".1f") is dropped.
pub fn trf(text: &str, args: &[(&str, String)]) -> String {
    format_holes(&tr(text), args)
}

/// Fill `{name}` and `{name:spec}` holes; `{{` / `}}` are literal braces.
pub fn format_holes(text: &str, args: &[(&str, String)]) -> String {
    let mut out = String::with_capacity(text.len() + 16);
    let mut chars = text.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        match c {
            '{' if matches!(chars.peek(), Some((_, '{'))) => {
                chars.next();
                out.push('{');
            }
            '}' if matches!(chars.peek(), Some((_, '}'))) => {
                chars.next();
                out.push('}');
            }
            '{' => {
                let rest = &text[i + 1..];
                if let Some(end) = rest.find('}') {
                    let hole = &rest[..end];
                    let name = hole.split(':').next().unwrap_or("");
                    if let Some((_, v)) = args.iter().find(|(k, _)| *k == name) {
                        out.push_str(v);
                    } else {
                        out.push('{');
                        out.push_str(hole);
                        out.push('}');
                    }
                    for _ in 0..hole.chars().count() + 1 {
                        chars.next();
                    }
                } else {
                    out.push('{');
                }
            }
            _ => out.push(c),
        }
    }
    out
}

/// `tr!("text")` or `tr!("text {n}", n = value)`.
#[macro_export]
macro_rules! tr {
    ($text:expr) => {
        $crate::i18n::tr($text)
    };
    ($text:expr, $($name:ident = $value:expr),+ $(,)?) => {
        $crate::i18n::trf($text, &[$((stringify!($name), ($value).to_string())),+])
    };
}

/// Plural form for "service / services": ru / uk have three, the rest two.
pub fn plural(n: i64, forms: &str, lang: &str) -> String {
    let f: Vec<&str> = forms.split('|').collect();
    let (one, few, many) = (f.first().copied().unwrap_or(""), f.get(1).copied().unwrap_or(""), f.get(2).copied().unwrap_or(""));
    if lang != "ru" && lang != "uk" {
        return if n == 1 { one } else { many }.to_string();
    }
    if n % 10 == 1 && n % 100 != 11 {
        one.to_string()
    } else if (2..=4).contains(&(n % 10)) && !(12..=14).contains(&(n % 100)) {
        few.to_string()
    } else {
        many.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn holes() {
        assert_eq!(format_holes("Ready — data read in {s:.1f} s", &[("s", "2.5".into())]), "Ready — data read in 2.5 s");
        assert_eq!(format_holes("{a} and {b}", &[("a", "1".into())]), "1 and {b}");
        assert_eq!(format_holes("{{x}}", &[]), "{x}");
    }

    #[test]
    fn plurals() {
        assert_eq!(plural(1, "служба|службы|служб", "ru"), "служба");
        assert_eq!(plural(3, "служба|службы|служб", "ru"), "службы");
        assert_eq!(plural(11, "служба|службы|служб", "ru"), "служб");
        assert_eq!(plural(2, "service|services|services", "en"), "services");
    }
}
