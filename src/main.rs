type Keymap = (Vec<Option<char>>, std::collections::BTreeMap<usize, u32>);
mod cli;
mod commands;
mod compositor;
mod config;
mod control;
mod events;
mod layout;
mod native;
mod rules;
mod wayland;
mod xkb;

use std::time::{Duration, Instant};

use signal_hook::consts::{SIGHUP, SIGUSR1, SIGUSR2};
use signal_hook::iterator::Signals;

use control::Action;
use std::io::Write;
use std::sync::mpsc::RecvTimeoutError;

use compositor::Keyboard;
use config::Config;
use layout::LayoutRegistry;

#[derive(Default)]
struct State {
    watch: Option<events::Watch>,
    focus: Option<compositor::Focus>,
    previous_layout: Option<String>,
    previous_text: String,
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

const HISTORY: Duration = Duration::from_secs(30);

impl State {
    fn expire(&mut self) {
        if self.last_time.is_some_and(|t| t.elapsed() >= HISTORY)
            || self.watch.as_ref().is_some_and(events::Watch::lost)
        {
            *self = Self::default();
        }
    }

    fn can_undo(&self) -> bool {
        self.watch.as_ref().is_some_and(|w| !w.lost())
            && self.last_time.is_some_and(|t| t.elapsed() < HISTORY)
            && !self.previous_text.is_empty()
            && !self.previous_text.contains(['\n', '\r', '\t'])
            && !self.last_translation.is_empty()
    }

    fn status(&self, config: &Config, registry: &mut LayoutRegistry) -> String {
        let backend = config.system.backend.resolve().unwrap_or("manual");
        let keyboard = Keyboard::query(&config.system, registry).unwrap_or_else(|e| {
            eprintln!("cannot query keyboard: {e}");
            None
        });
        let layouts = keyboard
            .as_ref()
            .filter(|_| config.system.sync_layouts)
            .and_then(Keyboard::layouts);
        let names = layouts.as_ref().unwrap_or(&config.layouts).join(", ");
        let active = keyboard
            .as_ref()
            .and_then(Keyboard::active)
            .unwrap_or("unknown");
        let undo = if self.can_undo()
            && self
                .focus
                .as_ref()
                .is_some_and(|f| f.check(&config.system).is_ok())
        {
            "yes"
        } else {
            "no"
        };
        let pid = std::process::id();
        let version = env!("CARGO_PKG_VERSION");
        format!("Daemon: running (PID {pid}, v{version})\nBackend: {backend}\nLayouts: {names}\nActive: {active}\nUndo: {undo}\n")
    }

    fn undo(&mut self, config: &Config, registry: &mut LayoutRegistry) -> Result<(), Error> {
        let previous = std::mem::take(self);
        if !previous.can_undo() {
            return Err("no correction available for undo".into());
        }
        let focus = previous
            .focus
            .filter(|f| f.can_select())
            .ok_or("no correction in this window")?;
        let count = previous.last_translation.chars().count();
        let check = || {
            if previous.watch.as_ref().is_some_and(events::Watch::lost)
                || !previous.last_time.is_some_and(|t| t.elapsed() < HISTORY)
            {
                return Err(std::io::Error::other("correction expired"));
            }
            focus.check(&config.system)
        };
        let selected = native::select_left(Some(count), config.tuning.max_selection_bytes, check)?;
        if selected != previous.last_translation {
            check()?;
            native::collapse_selection()?;
            return Err("text before cursor changed".into());
        }
        wayland::type_text(&previous.previous_text, &config.tuning, &focus, check)?;
        if let Some(layout) = previous.previous_layout {
            if let Err(e) = Keyboard::query(&config.system, registry).and_then(|keyboard| {
                check()?;
                keyboard.map_or(Ok(()), |k| k.switch(&layout))
            }) {
                eprintln!("could not restore keyboard layout: {e}");
            }
        }
        Ok(())
    }
}

fn process(
    action: Action,
    config: &Config,
    registry: &mut LayoutRegistry,
    state: &mut State,
    events: Option<&std::sync::mpsc::SyncSender<control::Request>>,
) -> Result<(), Error> {
    if action == Action::Undo {
        return state.undo(config, registry);
    }
    let clipboard = action == Action::Clipboard;
    let focus = if clipboard {
        compositor::Focus::default()
    } else {
        compositor::Focus::query(&config.system).map_err(|e| format!("cannot verify focus: {e}"))?
    };
    if !clipboard && state.focus.as_ref().is_some_and(|last| last != &focus) {
        *state = State::default();
    }
    let check = || {
        if state.watch.as_ref().is_some_and(events::Watch::lost) {
            return Err(std::io::Error::other("focus changed"));
        }
        focus.check(&config.system)
    };
    let limit = config.tuning.max_selection_bytes;
    let word = action == Action::Word;
    let automatic = word || action == Action::Line;
    let selected = if clipboard {
        native::read(limit, false)?
    } else if automatic {
        if !focus.can_select() {
            return Err("automatic selection requires a known non-terminal window".into());
        }
        if word {
            native::select_left(None, limit, check)?
        } else {
            native::select_line(limit, check)?
        }
    } else {
        wayland::selection(limit).map_err(|e| format!("cannot read selection: {e}"))?
    };
    let reject = |reason: &str| -> Error {
        if automatic && check().is_ok() {
            let _ = native::collapse_selection();
        }
        reason.to_owned().into()
    };
    if action == Action::Line && selected.contains(['\r', '\n', '\t']) {
        return Err(reject("expected one line without tabs"));
    }
    let (raw, suffix) = if word {
        let body =
            selected.trim_end_matches(|c: char| c.is_whitespace() || c.is_ascii_punctuation());
        if body.contains(char::is_whitespace) || selected.contains(['\r', '\n', '\t']) {
            return Err(reject("expected one word"));
        }
        (body.to_owned(), &selected[body.len()..])
    } else if action == Action::Collapse {
        (collapse_newlines(&selected), "")
    } else {
        (selected.clone(), "")
    };
    if raw.is_empty() {
        return Err(reject("selection is empty, nothing to do"));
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
    let is_cycle = !automatic
        && !clipboard
        && state.layouts == *targets
        && state.is_cycle(&raw, Instant::now());
    let (source, target_idx, original) = if is_cycle {
        let source = state
            .detected_source
            .as_ref()
            .ok_or("missing cycle source")?;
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
            return Err(reject("could not detect source layout, skipping"));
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
    let Some(mut translated) = registry.translate_between(original, &source, target) else {
        return Err(format!("translation from {source} to {target} failed").into());
    };
    translated.push_str(suffix);
    if clipboard {
        native::replace_clipboard(&selected, translated, limit)?;
        return Ok(());
    }
    let watch = if focus.can_select() && state.watch.is_none() {
        match (events, config.system.backend.resolve(), focus.id.as_ref()) {
            (Some(tx), Some(backend), Some(id)) => {
                events::Watch::start(backend, id.clone(), tx.clone())
                    .map_err(|e| {
                        eprintln!("undo unavailable: cannot subscribe to focus events: {e}")
                    })
                    .ok()
            }
            _ => None,
        }
    } else {
        None
    };
    let input_check = || {
        if watch.as_ref().is_some_and(events::Watch::lost) {
            return Err(std::io::Error::other("focus changed"));
        }
        check()
    };
    if let Err(e) = wayland::type_text(&translated, &config.tuning, &focus, input_check) {
        return Err(format!("could not type translation: {e}").into());
    }
    state.previous_layout = None;
    if let Some(keyboard) = keyboard.filter(|_| config.system.switch_after_replace) {
        if let Err(e) = input_check().and_then(|_| keyboard.switch(target)) {
            eprintln!("could not switch to {target}: {e}");
        } else {
            state.previous_layout = keyboard.active().map(str::to_owned);
        }
    }
    if watch.is_some() {
        state.watch = watch;
    }
    if !is_cycle {
        state.layouts.clone_from(targets);
        state.last_text = raw;
    }
    state.previous_text = if state.watch.is_some() && translated.chars().count() <= 256 {
        selected
    } else {
        String::new()
    };
    state.focus = Some(focus);
    state.detected_source = Some(source);
    state.current_target_index = target_idx;
    state.last_translation = translated;
    state.last_time = Some(Instant::now());
    Ok(())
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
        return process(Action::Selection, &config, &mut registry, &mut state, None)
            .map_err(|e| format!("no replacement made: {e}").into());
    }
    let (tx, requests) = std::sync::mpsc::sync_channel(4);
    let events = tx.clone();
    control::listen(tx.clone())?;
    let mut signals = Signals::new([SIGUSR1, SIGUSR2]).expect("can't install signal handlers");
    signals.add_signal(SIGHUP)?;
    std::thread::Builder::new().spawn(move || {
        for signal in signals.forever() {
            let action = match signal {
                SIGUSR1 => Action::Selection,
                SIGUSR2 => Action::Collapse,
                _ => Action::Reload,
            };
            if tx
                .send(control::Request {
                    action,
                    client: None,
                })
                .is_err()
            {
                break;
            }
        }
    })?;
    loop {
        let request = if let Some(time) = state.last_time {
            let remaining = HISTORY.saturating_sub(time.elapsed());
            let next = requests.recv_timeout(remaining);
            match next {
                Ok(request) => request,
                Err(RecvTimeoutError::Timeout) => {
                    state.expire();
                    continue;
                }
                Err(e) => return Err(e.into()),
            }
        } else {
            requests.recv()?
        };
        state.expire();
        if request.action == Action::FocusLost {
            continue;
        }
        if request.action == Action::Status {
            if let Some(mut client) = request.client {
                let status = state.status(&config, &mut registry);
                client
                    .set_write_timeout(Some(Duration::from_millis(500)))
                    .ok();
                let _ = client
                    .write_all(&[1])
                    .and_then(|_| client.write_all(status.as_bytes()));
            }
            continue;
        }
        let reload = request.action == Action::Reload;
        match std::fs::read_to_string(&path) {
            Ok(bytes) if reload || bytes != previous => match settings(&bytes, true) {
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
        if !reload {
            let result = process(
                request.action,
                &config,
                &mut registry,
                &mut state,
                Some(&events),
            );
            if let Err(e) = &result {
                eprintln!("{e}");
                if config.system.notify_errors {
                    let message = match request.action {
                        Action::Undo => "Cannot undo. Keep the cursor after the last correction in the same window.",
                        Action::Clipboard => "Cannot convert the clipboard. Copy plain text and try again.",
                        _ => "Cannot correct the text. Check the selection and keyboard layouts.",
                    };
                    if let Err(err) = wayland::capture(
                        "notify-send",
                        &["--app-name=layout-switcher", "Layout Switcher", message],
                        1024,
                    ) {
                        eprintln!("notification failed: {err}");
                    }
                }
            }
            if let Some(mut client) = request.client {
                let _ = client.write_all(&[u8::from(result.is_ok())]);
            }
        }
    }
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
    fn expired_history_forgets_both_texts_and_layout() {
        let mut state = State {
            last_time: Some(Instant::now() - HISTORY),
            last_text: "ghbdtn".into(),
            last_translation: "привет".into(),
            previous_text: "ghbdtn".into(),
            previous_layout: Some("en".into()),
            ..State::default()
        };
        state.expire();
        assert!(state.last_text.is_empty());
        assert!(state.previous_text.is_empty());
        assert!(state.last_translation.is_empty());
        assert!(state.previous_layout.is_none());
        assert!(state.last_time.is_none());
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
