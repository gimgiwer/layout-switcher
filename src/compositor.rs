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
            .map(|name| {
                let id = match name.as_str() {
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
                (registry.contains(id) || (system.sync_layouts && registry.ensure(id)))
                    .then(|| id.to_owned())
            })
            .collect();
        Ok(Some(Self {
            backend,
            device,
            names,
            current,
        }))
    }

    pub fn active(&self) -> Option<&str> {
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
        if self.active() == Some(target) {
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
