use crate::{cli, config::System, layout::LayoutRegistry};
use serde::Deserialize;
use serde_json::{json, Value};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::time::Duration;
use std::{env, net::Shutdown};

#[derive(Deserialize)]
struct Layouts {
    names: Vec<String>,
    current_idx: usize,
}

fn niri(request: Value) -> io::Result<Value> {
    let path = env::var_os("NIRI_SOCKET").ok_or(io::ErrorKind::NotConnected)?;
    let mut socket = UnixStream::connect(path)?;
    let timeout = Some(Duration::from_millis(300));
    socket.set_read_timeout(timeout)?;
    socket.set_write_timeout(timeout)?;
    writeln!(socket, "{request}")?;
    socket.shutdown(Shutdown::Write)?;
    let mut line = String::new();
    BufReader::new(socket.take(65536)).read_line(&mut line)?;
    let reply: Result<Value, String> = serde_json::from_str(&line)?;
    reply.map_err(io::Error::other)
}

pub struct Keyboard {
    backend: &'static str,
    device: String,
    // Keep the compositor index even when we skip an unsupported layout.
    names: Vec<Option<String>>,
    current: usize,
}

impl Keyboard {
    pub fn query(system: &System, registry: &mut LayoutRegistry) -> io::Result<Option<Self>> {
        let Some(backend) = system.backend.resolve() else {
            return Ok(None);
        };
        let (names, current, device) = if backend == "niri" {
            let mut response = niri(json!("KeyboardLayouts"))?;
            let layouts: Layouts = serde_json::from_value(
                response
                    .get_mut("KeyboardLayouts")
                    .ok_or_else(|| io::Error::other("missing layout list"))?
                    .take(),
            )?;
            (layouts.names, layouts.current_idx, String::new())
        } else {
            cli::query(backend)?
        };
        if current >= names.len() {
            return Err(io::Error::other("invalid keyboard layout index"));
        }
        let names = names
            .iter()
            .map(|name| resolve(name, system.sync_layouts, registry))
            .collect();
        Ok(Some(Self {
            backend,
            device,
            names,
            current,
        }))
    }

    pub fn active(&self) -> Option<&str> {
        if self.backend == "gnome" {
            return None;
        }
        self.names[self.current].as_deref()
    }

    pub fn layouts(&self) -> Option<Vec<String>> {
        let mut names = Vec::new();
        for name in self.names.iter().flatten() {
            if !names.contains(name) {
                names.push(name.clone());
            }
        }
        (names.len() >= 2).then_some(names)
    }

    pub fn switch(&self, target: &str) -> io::Result<()> {
        if self.backend == "gnome" || self.active() == Some(target) {
            return Ok(());
        }
        let Some(index) = self
            .names
            .iter()
            .position(|name| name.as_deref() == Some(target))
        else {
            return Ok(());
        };
        if self.backend != "niri" {
            return cli::switch(self.backend, &self.device, index);
        }
        let reply = niri(json!({"Action":{"SwitchLayout":{"layout":{"Index":index}}}}))?;
        if reply != "Handled" {
            return Err(io::Error::other("unexpected niri reply"));
        }
        Ok(())
    }
}

fn resolve(name: &str, sync: bool, registry: &mut LayoutRegistry) -> Option<String> {
    let id = match name {
        "English (US)" | "us" => "en",
        "Russian" => "ru",
        "German" => "de",
        "Ukrainian" | "ua" => "uk",
        "Belarusian" => "by",
        "Kazakh" => "kz",
        "English (Dvorak)" | "us(dvorak)" => "dvorak",
        "English (Colemak)" | "us(colemak)" => "colemak",
        other if registry.contains(other) => other,
        other => crate::xkb::code(other)?,
    };
    (registry.contains(id) || (sync && registry.ensure(id))).then(|| id.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sync_controls_loading_new_layouts() {
        let mut registry = LayoutRegistry::builtins();
        assert_eq!(resolve("French", false, &mut registry), None);
        assert!(!registry.contains("fr"));
        assert_eq!(
            resolve("French", true, &mut registry).as_deref(),
            Some("fr")
        );
        assert_eq!(
            registry.translate_between("qwerty", "en", "fr").as_deref(),
            Some("azerty")
        );
        assert_eq!(
            resolve("French", false, &mut registry).as_deref(),
            Some("fr")
        );
    }
}

#[derive(PartialEq, Default)]
pub struct Focus {
    pub id: Option<Value>,
    pub xwayland: bool,
    pub terminal: Option<crate::config::Shortcut>,
}

impl Focus {
    pub fn can_select(&self) -> bool {
        self.id.is_some() && self.terminal.is_none()
    }

    pub fn query(system: &System) -> io::Result<Self> {
        if !system.exclude_apps.is_empty()
            && (!matches!(system.backend.resolve(), Some("niri" | "sway" | "hyprland"))
                || env::var_os("XDG_RUNTIME_DIR").is_none())
        {
            return Err(io::Error::other(
                "cannot enforce app exclusions without focus information",
            ));
        }
        if env::var_os("XDG_RUNTIME_DIR").is_none() {
            return Ok(Self::default());
        }
        let (id, app, xwayland) = match system.backend.resolve() {
            Some("niri") => {
                let reply = niri(json!("FocusedWindow"))?;
                let w = &reply["FocusedWindow"];
                // niri reports the satellite as the Wayland client for X11 windows.
                let satellite = w["pid"]
                    .as_u64()
                    .and_then(|pid| std::fs::read_link(format!("/proc/{pid}/exe")).ok())
                    .is_some_and(|exe| exe.ends_with("xwayland-satellite"));
                (w["id"].clone(), w["app_id"].clone(), satellite)
            }
            Some("hyprland") => {
                let w: Value = serde_json::from_str(&crate::wayland::capture(
                    "hyprctl",
                    &["-j", "activewindow"],
                    65536,
                )?)?;
                (
                    w["address"].clone(),
                    w["class"].clone(),
                    w["xwayland"] == true,
                )
            }
            Some("sway") => {
                fn focused(w: &Value) -> Option<&Value> {
                    if w["focused"] == true {
                        return Some(w);
                    }
                    ["nodes", "floating_nodes"]
                        .into_iter()
                        .filter_map(|k| w[k].as_array())
                        .flatten()
                        .find_map(focused)
                }
                let tree: Value = serde_json::from_str(&crate::wayland::capture(
                    "swaymsg",
                    &["-r", "-t", "get_tree"],
                    4 << 20,
                )?)?;
                let w = focused(&tree).ok_or_else(|| io::Error::other("no focused window"))?;
                let x11 = w["shell"] == "xwayland" || w["window"].is_number();
                let app = if x11 {
                    &w["window_properties"]["class"]
                } else {
                    &w["app_id"]
                };
                (w["id"].clone(), app.clone(), x11)
            }
            _ => return Ok(Self::default()),
        };
        if id.is_null() {
            return Err(io::Error::other("no focused window"));
        }
        let app = app.as_str().unwrap_or_default().to_ascii_lowercase();
        if !system.exclude_apps.is_empty()
            && (app.is_empty()
                || system
                    .exclude_apps
                    .iter()
                    .any(|id| id.eq_ignore_ascii_case(&app)))
        {
            return Err(io::Error::other("excluded or unknown application"));
        }
        let terminal = system
            .terminal_apps
            .iter()
            .any(|id| id.eq_ignore_ascii_case(&app))
            || matches!(
                app.rsplit('.').next().unwrap_or_default(),
                "foot"
                    | "footclient"
                    | "kitty"
                    | "alacritty"
                    | "wezterm"
                    | "konsole"
                    | "terminal"
                    | "ghostty"
                    | "tilix"
                    | "ptyxis"
            );
        Ok(Self {
            id: Some(id),
            xwayland,
            terminal: terminal.then_some(system.terminal_paste),
        })
    }
    pub fn check(&self, system: &System) -> io::Result<()> {
        if self.id.is_some() && *self != Self::query(system)? {
            return Err(io::Error::other("focus changed"));
        }
        Ok(())
    }
}
