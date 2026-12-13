use xkbcommon::xkb;

// Keep the first 94 slots compatible with the user TOML format.
const ROWS: &[&str] = &[
    "TLDE AE01 AE02 AE03 AE04 AE05 AE06 AE07 AE08 AE09 AE10 AE11 AE12",
    "AD01 AD02 AD03 AD04 AD05 AD06 AD07 AD08 AD09 AD10 AD11 AD12 BKSL",
    "AC01 AC02 AC03 AC04 AC05 AC06 AC07 AC08 AC09 AC10 AC11",
    "AB01 AB02 AB03 AB04 AB05 AB06 AB07 AB08 AB09 AB10",
];

pub fn compile(code: &str, root: Option<&std::path::Path>) -> Option<crate::Keymap> {
    let (layout, variant) = code
        .strip_suffix(')')
        .and_then(|s| s.split_once('('))
        .unwrap_or((code, ""));
    if code.contains('\0') {
        return None;
    }
    let mut context =
        xkb::Context::new(xkb::CONTEXT_NO_ENVIRONMENT_NAMES | xkb::CONTEXT_NO_DEFAULT_INCLUDES);
    if context.get_raw_ptr().is_null() {
        return None;
    }
    let available = match root {
        Some(dir) => context.include_path_append(dir),
        None => context.include_path_append_default(),
    };
    if !available {
        return None;
    }
    context.set_log_level(xkb::LogLevel::Critical);
    let map = xkb::Keymap::new_from_names(
        &context,
        "evdev",
        "pc105",
        layout,
        variant,
        Some(String::new()),
        xkb::KEYMAP_COMPILE_NO_FLAGS,
    )?;
    let mut dead = std::collections::BTreeMap::new();
    let mut keys = Vec::with_capacity(188);
    for pair in [0, 2] {
        for row in ROWS {
            for level in pair..pair + 2 {
                for name in row.split_ascii_whitespace() {
                    let symbol = map.key_by_name(name).and_then(|key| {
                        if level >= map.num_levels_for_key(key, 0) {
                            return None;
                        }
                        let [sym] = map.key_get_syms_by_level(key, 0, level) else {
                            return None;
                        };
                        if xkb::keysym_get_name(*sym).starts_with("dead_") {
                            dead.insert(keys.len(), sym.raw() | 0x80000000);
                            return None;
                        }
                        char::from_u32(xkb::keysym_to_utf32(*sym)).filter(|ch| !ch.is_control())
                    });
                    keys.push(symbol);
                }
            }
        }
    }
    keys.iter()
        .flatten()
        .any(|ch| ch.is_alphabetic())
        .then_some((keys, dead))
}
