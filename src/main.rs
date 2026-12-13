type Keymap = (Vec<Option<char>>, std::collections::BTreeMap<usize, u32>);
mod cli;
mod commands;
mod compositor;
mod config;
mod layout;
mod native;
mod rules;
mod wayland;
mod xkb;

use std::time::{Duration, Instant};

use signal_hook::consts::{SIGHUP, SIGUSR1, SIGUSR2};
use signal_hook::iterator::Signals;

use compositor::Keyboard;
use config::Config;
use layout::LayoutRegistry;

#[derive(Default)]
struct State {
    layouts: Vec<String>,
    last_text: String,
    last_translation: String,
    last_time: Option<Instant>,
    detected_source: Option<String>,
    current_target_index: usize,
}

impl State {
    fn is_cycle(&self, raw: &str, now: Instant) -> bool {
        self.last_time.is_some_and(|t| {
            now.duration_since(t) < Duration::from_secs(2)
                && (raw == self.last_translation.as_str() || raw == self.last_text.as_str())
        })
    }
}

fn collapse_newlines(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut at_newline = false;

    for c in text.chars() {
        if c == '\n' || c == '\r' {
            if !at_newline {
                out.push('\n');
                at_newline = true;
            }
        } else {
            out.push(c);
            at_newline = false;
        }
    }

    out
}

fn process(collapse: bool, config: &Config, registry: &mut LayoutRegistry, state: &mut State) {
    let focus = match compositor::Focus::query(&config.system) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("cannot verify focus: {e}");
            return;
        }
    };
    let check = || focus.check(&config.system);
    let raw = match wayland::selection(config.tuning.max_selection_bytes) {
        Ok(text) => text,
        Err(e) => {
            eprintln!("cannot read selection: {e}");
            return;
        }
    };

    let raw = if collapse {
        collapse_newlines(&raw)
    } else {
        raw
    };

    if raw.is_empty() {
        eprintln!("selection is empty, nothing to do");
        return;
    }

    let keyboard = Keyboard::query(&config.system, registry).unwrap_or_else(|error| {
        eprintln!("using configured layouts: {error}");
        None
    });
    let synced = keyboard
        .as_ref()
        .filter(|_| config.system.sync_layouts)
        .and_then(Keyboard::layouts);
    let targets = synced.as_ref().unwrap_or(&config.layouts);
    let primary = if targets.contains(&config.primary) {
        &config.primary
    } else {
        &targets[0]
    };
    let is_cycle = state.layouts == *targets && state.is_cycle(&raw, Instant::now());
    let (source, target_idx, original) = if is_cycle {
        let Some(source) = state.detected_source.as_ref() else {
            return;
        };
        (
            source.clone(),
            (state.current_target_index + 1) % targets.len(),
            state.last_text.as_str(),
        )
    } else {
        let Some(source) = registry.detect_with_hint(
            &raw,
            targets,
            config.tuning.min_letter_hits,
            keyboard.as_ref().and_then(Keyboard::active),
        ) else {
            eprintln!("could not detect source layout, skipping");
            return;
        };
        let idx = targets
            .iter()
            .position(|name| {
                if &source == primary {
                    name != &source
                } else {
                    name == primary
                }
            })
            .expect("validated primary and secondary");
        (source, idx, raw.as_str())
    };
    let target = &targets[target_idx];
    let Some(translated) = registry.translate_between(original, &source, target) else {
        eprintln!("translation from {source} to {target} failed");
        return;
    };
    if let Err(e) = wayland::type_text(&translated, &config.tuning, focus.terminal, check) {
        eprintln!("could not type translation: {e}");
        return;
    }
    if let Some(keyboard) = keyboard.filter(|_| config.system.switch_after_replace) {
        if let Err(e) = check().and_then(|_| keyboard.switch(target)) {
            eprintln!("could not switch to {target}: {e}");
        }
    }
    if !is_cycle {
        state.layouts.clone_from(targets);
        state.last_text = raw;
    }
    state.detected_source = Some(source);
    state.current_target_index = target_idx;
    state.last_translation = translated;
    state.last_time = Some(Instant::now());
}

type Error = Box<dyn std::error::Error>;

fn settings(content: &str, strict: bool) -> Result<(Config, LayoutRegistry), Error> {
    let mut config = Config::parse(content)?;
    let mut registry = LayoutRegistry::load();
    for name in &config.layouts {
        registry.ensure(name);
    }
    let requested = config.layouts.len();
    config.validate(&registry)?;
    if strict && (requested != config.layouts.len() || registry.invalid_custom()) {
        return Err("unknown, duplicate or invalid layout".into());
    }
    Ok((config, registry))
}

fn doctor() -> Result<(), Error> {
    println!(
        "WAYLAND_DISPLAY = {}",
        std::env::var("WAYLAND_DISPLAY").unwrap_or_default()
    );
    let (config, mut registry) = settings(&Config::read(false)?, true)?;
    println!(
        "Config {:?}, layouts {:?}",
        config::config_dir(),
        config.layouts
    );
    println!(
        "Backend {}",
        config.system.backend.resolve().unwrap_or("manual")
    );
    use std::os::unix::fs::PermissionsExt;
    for tool in [
        "wl-paste",
        "wl-copy",
        "wtype",
        "busctl",
        "gsettings",
        "hyprctl",
        "swaymsg",
    ] {
        let path = std::env::var_os("PATH").unwrap_or_default();
        let available = std::env::split_paths(&path).any(|d| {
            d.join(tool)
                .metadata()
                .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        });
        println!("{tool} = {available}");
    }
    let ipc = Keyboard::query(&config.system, &mut registry);
    if let Err(e) = &ipc {
        println!("IPC error: {e}")
    }
    if let Ok(Some(k)) = &ipc {
        println!("Detected {:?}, active {:?}", k.layouts(), k.active());
    }
    native::doctor()?;
    ipc?;
    Ok(())
}

fn main() -> Result<(), Error> {
    let once = match commands::run()? {
        commands::Mode::Done => return Ok(()),
        commands::Mode::Daemon => false,
        commands::Mode::Once => true,
    };
    if std::env::var_os("WAYLAND_DISPLAY").is_none() {
        return Err("WAYLAND_DISPLAY is not set".into());
    }
    let path = config::config_dir()
        .ok_or("set HOME or XDG_CONFIG_HOME")?
        .join("config.toml");
    let _lock = if once { None } else { Some(commands::lock()?) };
    let mut previous = Config::read(!once)?;
    let (mut config, mut registry) = settings(&previous, false)?;
    let mut state = State::default();
    if once {
        config.tuning.once = true;
        process(false, &config, &mut registry, &mut state);
        if state.last_time.is_none() {
            return Err("no replacement made".into());
        }
        return Ok(());
    }
    let mut signals = Signals::new([SIGUSR1, SIGUSR2]).expect("can't install signal handlers");
    signals.add_signal(SIGHUP)?;
    for sig in signals.forever() {
        match std::fs::read_to_string(&path) {
            Ok(bytes) if sig == SIGHUP || bytes != previous => match settings(&bytes, true) {
                Ok(next) => {
                    (config, registry) = next;
                    state = State::default();
                    previous = bytes;
                }
                Err(e) => eprintln!("reload failed, keeping previous settings: {e}"),
            },
            Err(e) => eprintln!("cannot reload {}: {e}", path.display()),
            _ => (),
        }
        if sig != SIGHUP {
            process(sig == SIGUSR2, &config, &mut registry, &mut state);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_collapse_newlines() {
        let text = "line1\n\n\nline2\r\n\r\nline3";
        assert_eq!(collapse_newlines(text), "line1\nline2\nline3");
    }

    #[test]
    fn collapse_newlines_handles_standalone_cr() {
        assert_eq!(
            collapse_newlines("line1\rline2\r\rline3"),
            "line1\nline2\nline3"
        );
    }

    #[test]
    fn test_state_cycle_logic() {
        let mut state = State::default();
        let now = Instant::now();

        assert!(!state.is_cycle("привет", now));

        state.last_text = "ghbdtn".to_string();
        state.last_translation = "привет".to_string();
        state.last_time = Some(now);

        let now2 = now + Duration::from_millis(1999);
        // Cycles when raw equals last translation
        assert!(state.is_cycle("привет", now2));
        // Cycles when raw equals last text (robustness fix)
        assert!(state.is_cycle("ghbdtn", now2));

        assert!(!state.is_cycle("other", now2));
        let now3 = now + Duration::from_secs(2);
        assert!(!state.is_cycle("привет", now3));
    }
}
