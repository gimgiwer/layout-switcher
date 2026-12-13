mod config;
mod layout;
mod wayland;

use std::time::{Duration, Instant};

use signal_hook::consts::{SIGUSR1, SIGUSR2};
use signal_hook::iterator::Signals;

use config::Config;
use layout::LayoutRegistry;

#[derive(Default)]
struct State {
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

fn process(collapse: bool, config: &Config, registry: &LayoutRegistry, state: &mut State) {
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

    let now = Instant::now();
    let is_cycle = state.is_cycle(&raw, now);

    let targets = &config.layouts;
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
        let Some(source) = registry.detect_source(&raw, targets, config.tuning.min_letter_hits)
        else {
            eprintln!("could not detect source layout, skipping");
            return;
        };
        let idx = targets
            .iter()
            .position(|name| {
                if source == config.primary {
                    name != &source
                } else {
                    name == &config.primary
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
    if let Err(e) = wayland::type_text(&translated, &config.tuning) {
        eprintln!("could not type translation: {e}");
        return;
    }
    if !is_cycle {
        state.last_text = raw;
    }
    state.detected_source = Some(source);
    state.current_target_index = target_idx;
    state.last_translation = translated;
    state.last_time = Some(Instant::now());
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    if std::env::var_os("WAYLAND_DISPLAY").is_none() {
        eprintln!("WAYLAND_DISPLAY is not set, wl-copy/wtype won't work");
        std::process::exit(1);
    }

    let mut config = Config::load()?;
    let registry = LayoutRegistry::load(&config.layouts);
    config.validate(&registry)?;
    let mut state = State::default();

    let mut signals = Signals::new([SIGUSR1, SIGUSR2]).expect("can't install signal handlers");

    for sig in signals.forever() {
        process(sig == SIGUSR2, &config, &registry, &mut state);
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
