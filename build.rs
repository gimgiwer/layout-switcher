type Keymap = (Vec<Option<char>>, std::collections::BTreeMap<usize, u32>);
#[path = "src/keymap.rs"]
mod keymap;
#[path = "src/rules.rs"]
mod rules;

use std::{env, fs, path::PathBuf};

fn main() {
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    compose(&out);
    println!("cargo:rerun-if-changed=src/keymap.rs");
    println!("cargo:rerun-if-changed=src/rules.rs");
    if env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("musl") {
        return;
    }
    // Use the host library so the release binaries stay fully static.
    println!("cargo:rerun-if-changed=/usr/share/X11/xkb");
    let rules = fs::read_to_string("/usr/share/X11/xkb/rules/evdev.lst")
        .expect("install xkeyboard-config or xkb-data");
    let mut tables = String::new();
    for (code, _) in rules::descriptions(&rules) {
        if let Some((keys, dead)) =
            keymap::compile(&code, Some(std::path::Path::new("/usr/share/X11/xkb")))
        {
            tables.push_str(&code);
            tables.push('\t');
            tables.extend(keys.into_iter().map(|ch| ch.unwrap_or('\0')));
            tables.push('\t');
            tables.push_str(&serde_json::to_string(&dead).unwrap());
            tables.push('\n');
        }
    }
    assert!(!tables.is_empty(), "no XKB layouts compiled");

    fs::write(out.join("tables"), tables).unwrap();
    fs::write(out.join("evdev.lst"), rules).unwrap();
}

fn compose(out: &std::path::Path) {
    use xkbcommon::xkb;
    const FILE: &str = "/usr/share/X11/locale/en_US.UTF-8/Compose";
    println!("cargo:rerun-if-changed={FILE}");
    let table = fs::read_to_string(FILE).expect("install libx11-data or libx11");
    let sym = |s: &str| xkb::keysym_from_name(s.trim_matches(['<', '>']), xkb::KEYSYM_NO_FLAGS);
    let letter = |s: &str| char::from_u32(xkb::keysym_to_utf32(sym(s))).filter(|c| !c.is_control());
    let mut pairs = String::from("&[");
    for line in table.lines() {
        let Some((keys, value)) = line.split_once(':') else {
            continue;
        };
        let Some(result) = value.split('"').nth(1).filter(|s| s.chars().count() == 1) else {
            continue;
        };
        let keys: Vec<_> = keys.split_whitespace().collect();
        let (first, last) = match keys.as_slice() {
            [a, b] if a.starts_with("<dead_") => (sym(a).raw() | 0x80000000, b),
            ["<Multi_key>", a, b] => {
                let Some(ch) = letter(a) else { continue };
                (ch as u32, b)
            }
            _ => continue,
        };
        if let Some(last) = letter(last) {
            pairs.push_str(&format!(
                "({first},{last:?},{:?}),",
                result.chars().next().unwrap()
            ));
        }
    }
    pairs.push(']');
    fs::write(out.join("compose.rs"), pairs).unwrap();
}
