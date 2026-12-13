use std::{collections::HashMap, sync::LazyLock};

#[cfg(not(target_env = "musl"))]
#[path = "keymap.rs"]
mod keymap;
#[cfg(not(target_env = "musl"))]
pub fn compile(code: &str) -> Option<crate::Keymap> {
    keymap::compile(code, None)
}

#[cfg(target_env = "musl")]
pub fn compile(code: &str) -> Option<crate::Keymap> {
    include_str!(concat!(env!("OUT_DIR"), "/tables"))
        .lines()
        .filter_map(|line| line.split_once('\t'))
        .find(|(name, _)| *name == code)
        .and_then(|(_, table)| {
            let (keys, dead) = table.split_once('\t')?;
            Some((
                keys.chars().map(|ch| (ch != '\0').then_some(ch)).collect(),
                serde_json::from_str(dead).ok()?,
            ))
        })
}

pub fn rules() -> &'static str {
    #[cfg(target_env = "musl")]
    {
        include_str!(concat!(env!("OUT_DIR"), "/evdev.lst"))
    }
    #[cfg(not(target_env = "musl"))]
    {
        static RULES: LazyLock<String> = LazyLock::new(|| {
            let root =
                std::env::var_os("XKB_CONFIG_ROOT").unwrap_or_else(|| "/usr/share/X11/xkb".into());
            std::fs::read_to_string(std::path::Path::new(&root).join("rules/evdev.lst"))
                .unwrap_or_default()
        });
        &RULES
    }
}

pub fn code(name: &str) -> Option<&'static str> {
    static NAMES: LazyLock<HashMap<String, String>> = LazyLock::new(|| {
        let mut names = HashMap::new();
        for (code, label) in crate::rules::descriptions(rules()) {
            names
                .entry(label.to_owned())
                .or_insert_with(|| code.clone());
            names.insert(code.clone(), code);
        }
        names
    });
    NAMES.get(name).map(String::as_str)
}
