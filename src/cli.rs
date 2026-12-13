use crate::wayland::capture;
use serde::Deserialize;
use std::io;

type Keyboard = (Vec<String>, usize, String);

pub fn query(backend: &str) -> io::Result<Keyboard> {
    match backend {
        "kde" => plasma(),
        "gnome" => gnome(&capture(
            "gsettings",
            &["get", "org.gnome.desktop.input-sources", "sources"],
            65536,
        )?),
        "sway" => sway(&capture("swaymsg", &["-r", "-t", "get_inputs"], 1 << 20)?),
        "hyprland" => {
            let devices = capture("hyprctl", &["-j", "devices"], 1 << 20)?;
            hyprland(&devices, crate::xkb::rules())
        }
        _ => Err(io::ErrorKind::Unsupported.into()),
    }
}

fn dbus<T: serde::de::DeserializeOwned>(args: &[&str]) -> io::Result<T> {
    let mut call = vec![
        "--user",
        "--json=short",
        "call",
        "org.kde.keyboard",
        "/Layouts",
        "org.kde.KeyboardLayouts",
    ];
    call.extend_from_slice(args);
    #[derive(Deserialize)]
    struct Reply<T> {
        data: (T,),
    }
    let reply: Reply<T> = serde_json::from_str(&capture("busctl", &call, 65536)?)?;
    Ok(reply.data.0)
}

fn plasma() -> io::Result<Keyboard> {
    let layouts: Vec<(String, String, String)> = dbus(&["getLayoutsList"])?;
    let names = layouts
        .into_iter()
        .map(|(code, _, description)| {
            if crate::xkb::code(&description).is_some() {
                description
            } else {
                code
            }
        })
        .collect();
    Ok((names, dbus(&["getLayout"])?, String::new()))
}

fn gnome(sources: &str) -> io::Result<Keyboard> {
    // GSettings prints a GVariant array of (type, id) pairs.
    let mut names = Vec::new();
    for pair in sources
        .trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .split("),")
    {
        let Some((kind, id)) = pair
            .trim()
            .trim_start_matches('(')
            .trim_end_matches(')')
            .split_once(',')
        else {
            continue;
        };
        if kind.trim() != "'xkb'" {
            continue;
        }
        let id = id.trim().trim_matches(char::from(39));
        let code = id.split_once('+').map_or_else(
            || id.to_owned(),
            |(name, variant)| format!("{name}({variant})"),
        );
        names.push(code);
    }
    if names.is_empty() {
        return Err(io::Error::other("no GNOME XKB sources"));
    }
    Ok((names, 0, String::new()))
}

fn sway(json: &str) -> io::Result<Keyboard> {
    #[derive(Deserialize)]
    struct Input {
        identifier: String,
        r#type: String,
        xkb_layout_names: Option<Vec<String>>,
        xkb_active_layout_index: Option<usize>,
    }

    // Media buttons and other single-layout devices can appear first.
    serde_json::from_str::<Vec<Input>>(json)?
        .into_iter()
        .filter(|input| input.r#type == "keyboard")
        .find_map(|input| {
            let names = input.xkb_layout_names?;
            let index = input.xkb_active_layout_index?;
            (names.len() >= 2 && index < names.len()).then_some((names, index, input.identifier))
        })
        .ok_or_else(|| io::Error::other("no Sway keyboard with multiple layouts"))
}

fn hyprland(json: &str, rules: &str) -> io::Result<Keyboard> {
    #[derive(Deserialize)]
    struct Devices {
        keyboards: Vec<HyprKeyboard>,
    }
    #[derive(Deserialize)]
    struct HyprKeyboard {
        main: bool,
        name: String,
        layout: String,
        variant: String,
        active_keymap: String,
    }

    let keyboard = serde_json::from_str::<Devices>(json)?
        .keyboards
        .into_iter()
        .find(|k| k.main)
        .ok_or_else(|| io::Error::other("no main Hyprland keyboard"))?;
    let mut variants = keyboard.variant.split(',');
    let names: Vec<_> = keyboard
        .layout
        .split(',')
        .map(|code| {
            let code = code.trim();
            match variants.next().unwrap_or_default().trim() {
                "" => code.to_owned(),
                variant => format!("{code}({variant})"),
            }
        })
        .collect();

    // Hyprland reports the current layout by its XKB description.
    for (code, label) in crate::rules::descriptions(rules) {
        if label == keyboard.active_keymap {
            if let Some(index) = names.iter().position(|name| name == &code) {
                return Ok((names, index, keyboard.name));
            }
        }
    }
    Err(io::Error::other("unknown active Hyprland layout"))
}

fn valid_device(device: &str) -> bool {
    // Both CLIs join arguments into a compositor command.
    device.starts_with(|c: char| c.is_ascii_alphanumeric())
        && device
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_.:-".contains(&c))
        && device != "all"
        && !device.starts_with("type:")
}

fn accepted(backend: &str, reply: &str) -> io::Result<bool> {
    match backend {
        "sway" => {
            let results: Vec<serde_json::Value> = serde_json::from_str(reply)?;
            Ok(results.len() == 1 && results[0]["success"] == true)
        }
        "hyprland" => Ok(reply.trim() == "ok"),
        _ => Err(io::ErrorKind::Unsupported.into()),
    }
}

pub fn switch(backend: &str, device: &str, index: usize) -> io::Result<()> {
    if backend == "kde" {
        return if dbus::<bool>(&["setLayout", "u", &index.to_string()])? {
            Ok(())
        } else {
            Err(io::Error::other("Plasma rejected layout switch"))
        };
    }
    if !valid_device(device) {
        return Err(io::Error::other("unsupported keyboard identifier"));
    }
    let index = index.to_string();
    let reply = match backend {
        "sway" => capture(
            "swaymsg",
            &["-r", "input", device, "xkb_switch_layout", &index],
            4096,
        )?,
        "hyprland" => capture("hyprctl", &["switchxkblayout", device, &index], 4096)?,
        _ => return Err(io::ErrorKind::Unsupported.into()),
    };
    if accepted(backend, &reply)? {
        return Ok(());
    }
    Err(io::Error::other("compositor rejected layout switch"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_individual_keyboard_names_are_allowed() {
        for id in ["", "*", "all", "-a", "kbd;reload", "type:keyboard", "kbd 1"] {
            assert!(!valid_device(id), "{id}");
        }
        assert!(valid_device("1:1:AT_Keyboard"));
        assert!(valid_device("at-keyboard"));
    }

    #[test]
    fn check_switch_confirmation_even_on_clean_exit() {
        assert!(accepted("hyprland", "ok\n").unwrap());
        assert!(!accepted("hyprland", "device not found").unwrap());
        assert!(accepted("sway", r#"[{"success":true}]"#).unwrap());
        assert!(!accepted("sway", r#"[{"success":false}]"#).unwrap());
        assert!(!accepted("sway", r#"[{"success":true},{"success":false}]"#).unwrap());
        assert!(!accepted("sway", "[]").unwrap());
    }

    #[test]
    fn sway_skips_media_buttons_and_keeps_device_index() {
        let reply = r#"[
            {"type":"pointer","identifier":"2:3:Mouse"},
            {"type":"keyboard","identifier":"0:0:Power_Button","xkb_layout_names":["English (US)"],"xkb_active_layout_index":0},
            {"type":"keyboard","identifier":"1:1:AT_Keyboard","xkb_layout_names":["French","Russian","English (US)"],"xkb_active_layout_index":2}
        ]"#;
        assert_eq!(
            sway(reply).unwrap(),
            (
                vec!["French".into(), "Russian".into(), "English (US)".into()],
                2,
                "1:1:AT_Keyboard".into()
            )
        );
        assert!(sway(&reply.replace(":2}", ":3}")).is_err());
    }

    #[test]
    fn hyprland_keeps_empty_variant_slots_and_main_keyboard() {
        let reply = r#"{"keyboards":[
            {"name":"power-button","main":false,"layout":"us","variant":"","active_keymap":"English (US)"},
            {"name":"at-keyboard","main":true,"layout":"ru,us,us","variant":",dvorak,","active_keymap":"English (Dvorak)"}
        ]}"#;
        let rules =
            "! layout\n  us English (US)\n  ru Russian\n! variant\n  dvorak us: English (Dvorak)";
        assert_eq!(
            hyprland(reply, rules).unwrap(),
            (
                vec!["ru".into(), "us(dvorak)".into(), "us".into()],
                1,
                "at-keyboard".into()
            )
        );
        assert_eq!(
            hyprland(&reply.replace("English (Dvorak)", "Russian"), rules)
                .unwrap()
                .1,
            0
        );
        assert!(hyprland(reply, "").is_err());
    }
}
