use std::{collections::HashMap, fs, io, sync::LazyLock};
use xkeysym::Keysym;

pub fn descriptions(rules: &str) -> impl Iterator<Item = (String, &str)> {
    let mut section = "";
    rules.lines().filter_map(move |line| {
        let (key, rest) = line.trim().split_once(char::is_whitespace)?;
        let rest = rest.trim();
        match (key, section) {
            ("!", _) => {
                section = rest;
                None
            }
            (_, "layout") => Some((key.to_owned(), rest)),
            (_, "variant") => {
                let (base, label) = rest.split_once(": ")?;
                Some((format!("{base}({key})"), label))
            }
            _ => None,
        }
    })
}

pub fn code(name: &str) -> Option<&'static str> {
    static NAMES: LazyLock<HashMap<String, String>> = LazyLock::new(|| {
        let mut names = HashMap::new();
        if let Ok(rules) = fs::read_to_string("/usr/share/X11/xkb/rules/evdev.lst") {
            for (code, label) in descriptions(&rules) {
                names
                    .entry(label.to_owned())
                    .or_insert_with(|| code.clone());
                names.insert(code.clone(), code);
            }
        }
        names
    });
    NAMES.get(name).map(String::as_str)
}

fn character(symbol: &str) -> Option<char> {
    static SYMBOLS: LazyLock<HashMap<&str, char>> = LazyLock::new(|| {
        (0..=0xffff)
            .filter_map(|id| {
                let key = Keysym::new(id);
                Some((key.name()?.strip_prefix("XK_")?, key.key_char()?))
            })
            .collect()
    });
    let symbol = symbol.trim();
    SYMBOLS
        .get(symbol)
        .copied()
        .or_else(|| {
            let hex = symbol.strip_prefix('U')?;
            char::from_u32(u32::from_str_radix(hex, 16).ok()?)
        })
        .filter(|c| !c.is_control())
}

pub fn compile(code: &str) -> io::Result<Vec<Option<char>>> {
    let (layout, variant) = code
        .strip_suffix(')')
        .and_then(|s| s.split_once('('))
        .unwrap_or((code, ""));
    let map = crate::wayland::capture(
        "xkbcli",
        &["compile-keymap", "--layout", layout, "--variant", variant],
        1 << 20,
    )?;
    let mut keys = vec![None; 94];
    for line in map.lines() {
        let Some((name, definition)) = line
            .trim_start()
            .strip_prefix("key <")
            .and_then(|s| s.split_once('>'))
        else {
            continue;
        };
        let Some((_, symbols)) = definition.split_once('[') else {
            continue;
        };
        let Some((symbols, _)) = symbols.split_once(']') else {
            continue;
        };
        // The TOML format stores each row twice, first plain and then shifted.
        let (index, width) = match name {
            "TLDE" => (0, 13),
            "BKSL" => (38, 13),
            _ => {
                let Some((row, num)) = name.split_at_checked(2) else {
                    continue;
                };
                let Ok(n) = num.parse::<usize>() else {
                    continue;
                };
                match (row, n) {
                    ("AE", 1..=12) => (n, 13),
                    ("AD", 1..=12) => (25 + n, 13),
                    ("AC", 1..=11) => (51 + n, 11),
                    ("AB", 1..=10) => (73 + n, 10),
                    _ => continue,
                }
            }
        };
        for (level, sym) in symbols.split(',').take(2).enumerate() {
            keys[index + level * width] = character(sym);
        }
    }
    if !keys.iter().flatten().any(|c| c.is_alphabetic()) {
        return Err(io::Error::other("no printable XKB letters"));
    }
    Ok(keys)
}
