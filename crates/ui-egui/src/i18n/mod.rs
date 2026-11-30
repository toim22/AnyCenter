//! Embedded TSV catalogs (ArtCraft `i18n/catalog.rs`): `source<TAB>translation` per line,
//! `#` comments. English is the source language, so a missing entry falls back to English.
//! Placeholders like `{name}` must survive translation.

use std::collections::HashMap;
use std::sync::{OnceLock, RwLock};

pub struct Language {
    pub code: &'static str,
    pub label: &'static str,
    tsv: &'static str,
}

pub const LANGUAGES: &[Language] = &[
    Language { code: "en", label: "English", tsv: "" },
    Language { code: "pt-BR", label: "Português (Brasil)", tsv: include_str!("catalogs/pt-BR.tsv") },
    Language { code: "es", label: "Español", tsv: include_str!("catalogs/es.tsv") },
];

static TABLES: OnceLock<HashMap<&'static str, HashMap<&'static str, &'static str>>> = OnceLock::new();
static CURRENT: RwLock<&'static str> = RwLock::new("en");

fn tables() -> &'static HashMap<&'static str, HashMap<&'static str, &'static str>> {
    TABLES.get_or_init(|| {
        LANGUAGES
            .iter()
            .map(|l| {
                let map = l
                    .tsv
                    .lines()
                    .filter(|line| !line.trim().is_empty() && !line.starts_with('#'))
                    .filter_map(|line| line.split_once('\t'))
                    .map(|(k, v)| (k, v.trim_end_matches('\r')))
                    .collect();
                (l.code, map)
            })
            .collect()
    })
}

/// Resolve `auto` with `ANYCENTER_LOCALE`, then the Windows UI language.
pub fn resolve(setting: &str) -> &'static str {
    let wanted = std::env::var("ANYCENTER_LOCALE")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| if setting == "auto" || setting.is_empty() { system_locale() } else { setting.to_string() });
    let w = wanted.to_ascii_lowercase();
    LANGUAGES
        .iter()
        .find(|l| l.code.to_ascii_lowercase() == w)
        .or_else(|| LANGUAGES.iter().find(|l| w.starts_with(&l.code[..2].to_ascii_lowercase())))
        .map(|l| l.code)
        .unwrap_or("en")
}

#[cfg(windows)]
fn system_locale() -> String {
    // LOCALE_NAME_MAX_LENGTH = 85
    #[link(name = "kernel32")]
    extern "system" {
        fn GetUserDefaultLocaleName(lp: *mut u16, cch: i32) -> i32;
    }
    let mut buf = [0u16; 85];
    let n = unsafe { GetUserDefaultLocaleName(buf.as_mut_ptr(), buf.len() as i32) };
    if n <= 1 {
        return "en".into();
    }
    String::from_utf16_lossy(&buf[..(n - 1) as usize])
}

#[cfg(not(windows))]
fn system_locale() -> String {
    std::env::var("LANG").unwrap_or_else(|_| "en".into()).replace('_', "-")
}

pub fn set_language(setting: &str) {
    let code = resolve(setting);
    if let Ok(mut c) = CURRENT.write() {
        *c = code;
    }
}

pub fn current() -> &'static str {
    CURRENT.read().map(|c| *c).unwrap_or("en")
}

/// Translate a UI string.
pub fn t(source: &str) -> String {
    let lang = current();
    tables()
        .get(lang)
        .and_then(|m| m.get(source))
        .map(|s| s.to_string())
        .unwrap_or_else(|| source.to_string())
}

/// Translate and fill `{placeholders}`.
pub fn tf(source: &str, args: &[(&str, &str)]) -> String {
    let mut s = t(source);
    for (k, v) in args {
        s = s.replace(&format!("{{{k}}}"), v);
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalogs_keep_placeholders() {
        for l in LANGUAGES {
            for line in l.tsv.lines().filter(|x| !x.starts_with('#') && !x.trim().is_empty()) {
                let (k, v) = line.split_once('\t').unwrap_or_else(|| panic!("{}: bad line {line:?}", l.code));
                let ph = |s: &str| {
                    let mut p: Vec<String> =
                        s.split('{').skip(1).filter_map(|x| x.split_once('}').map(|y| y.0.to_string())).collect();
                    p.sort();
                    p
                };
                assert_eq!(ph(k), ph(v), "{}: placeholders differ in {k:?}", l.code);
            }
        }
    }

    /// Every `t("…")`/`tf("…")` literal in the UI source has an entry in every catalog.
    #[test]
    fn catalogs_cover_ui_strings() {
        let sources = [include_str!("../app.rs"), include_str!("../lib.rs"), include_str!("../theme.rs")];
        let mut keys = Vec::new();
        for src in sources {
            for marker in ["t(\"", "tf(\""] {
                for (i, _) in src.match_indices(marker) {
                    let prev = src[..i].chars().last().unwrap_or(' ');
                    if prev.is_alphanumeric() || prev == '_' {
                        continue;
                    }
                    let rest = &src[i + marker.len()..];
                    if let Some(end) = rest.find('"') {
                        keys.push(&rest[..end]);
                    }
                }
            }
        }
        assert!(keys.len() > 100, "found only {} UI strings", keys.len());
        for l in LANGUAGES.iter().filter(|l| l.code != "en") {
            let table = &tables()[l.code];
            let missing: Vec<_> = keys.iter().filter(|k| !table.contains_key(*k)).collect();
            assert!(missing.is_empty(), "{} is missing {missing:?}", l.code);
        }
    }

    #[test]
    fn fallback() {
        set_language("pt-BR");
        assert_eq!(t("Install"), "Instalar");
        assert_eq!(t("__missing__"), "__missing__");
        set_language("en");
        assert_eq!(tf("{name} is ready", &[("name", "X")]), "X is ready");
    }
}
