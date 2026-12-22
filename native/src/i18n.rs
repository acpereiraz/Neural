//! Interface languages. Portuguese is the source text.
use std::{
    collections::HashMap,
    sync::{
        LazyLock,
        atomic::{AtomicU8, Ordering},
    },
};

static LANG: AtomicU8 = AtomicU8::new(0);
static TABLE: LazyLock<HashMap<&str, [&str; 2]>> = LazyLock::new(|| {
    include_str!("i18n.tsv")
        .lines()
        .filter_map(|line| {
            let mut row = line.split('\t');
            Some((row.next()?, [row.next()?, row.next()?]))
        })
        .collect()
});

/// Accepts pt, en or es. Anything else follows Windows.
pub fn set(lang: &str) {
    let n = match lang {
        "pt" => 0,
        "en" => 1,
        "es" => 2,
        _ => system(),
    };
    LANG.store(n, Ordering::Relaxed);
}
#[cfg(windows)]
fn system() -> u8 {
    // The primary language is in the lower ten bits.
    match unsafe { windows_sys::Win32::Globalization::GetUserDefaultUILanguage() } & 0x3ff {
        0x16 => 0,
        0x0a => 2,
        _ => 1,
    }
}
#[cfg(not(windows))]
fn system() -> u8 {
    0
}
pub fn current() -> &'static str {
    ["pt", "en", "es"][usize::from(LANG.load(Ordering::Relaxed))]
}
pub fn t(text: &'static str) -> &'static str {
    match LANG.load(Ordering::Relaxed) {
        0 => text,
        n => TABLE.get(text).map_or(text, |row| row[usize::from(n) - 1]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_interface_text_is_translated() {
        let call = regex::Regex::new(r#"\bt\(\s*"((?:[^"\\]|\\.)*)""#).unwrap();
        // Texts kept in lists reach t() through a variable; accents identify most of them.
        let literal = regex::Regex::new(r#""((?:[^"\\\n]|\\.)*)""#).unwrap();
        let mut missing = std::collections::BTreeSet::new();
        for source in [
            include_str!("main.rs"),
            include_str!("workspace.rs"),
            include_str!("balances.rs"),
            include_str!("terminal.rs"),
            include_str!("review_panel.rs"),
            include_str!("settings_panel.rs"),
            include_str!("brain_view/mod.rs"),
        ] {
            let source = source.split("#[cfg(test)]").next().unwrap();
            let accented = literal
                .captures_iter(source)
                .filter(|c| c[1].chars().any(|c| "áàâãéêíóôõúçÁÉÍÓÚ".contains(c)));
            for found in call.captures_iter(source).chain(accented) {
                let text = found[1].replace("\\\"", "\"");
                if !TABLE.contains_key(text.as_str()) {
                    missing.insert(text);
                }
            }
        }
        for own in ["Português", "Español"] {
            missing.remove(own);
        }
        assert!(missing.is_empty(), "{missing:#?}");
        for (text, row) in TABLE.iter() {
            assert!(row.iter().all(|s| !s.is_empty()), "{text}");
        }
    }
}
