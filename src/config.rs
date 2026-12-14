use crate::layout::LayoutRegistry;
use serde::{Deserialize, Serialize};
use std::{env, fs, io, path::PathBuf};

#[derive(Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub system: System,
    pub primary: String,
    pub layouts: Vec<String>,
    pub tuning: Tuning,
}

#[derive(Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Tuning {
    pub min_letter_hits: usize,
    pub max_selection_bytes: usize,
    pub paste: bool,
    #[serde(skip)]
    pub once: bool,
    pub clipboard_delay_ms: u64,
}

#[derive(Deserialize, Serialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Backend {
    #[default]
    Auto,
    Niri,
    Sway,
    Hyprland,
    Kde,
    Gnome,
    Manual,
}

impl Backend {
    pub fn resolve(&self) -> Option<&'static str> {
        match self {
            Self::Auto => [
                ("NIRI_SOCKET", "niri"),
                ("SWAYSOCK", "sway"),
                ("HYPRLAND_INSTANCE_SIGNATURE", "hyprland"),
            ]
            .into_iter()
            .find_map(|(var, name)| env::var_os(var).filter(|s| !s.is_empty()).map(|_| name))
            .or_else(|| {
                env::var("XDG_CURRENT_DESKTOP")
                    .ok()?
                    .split(':')
                    .find_map(|name| match name.to_ascii_lowercase().as_str() {
                        "kde" => Some("kde"),
                        "gnome" => Some("gnome"),
                        _ => None,
                    })
            }),
            Self::Kde => Some("kde"),
            Self::Gnome => Some("gnome"),
            Self::Manual => None,
            Self::Niri => Some("niri"),
            Self::Sway => Some("sway"),
            Self::Hyprland => Some("hyprland"),
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct System {
    pub backend: Backend,
    pub notify_errors: bool,
    pub exclude_apps: Vec<String>,
    pub terminal_apps: Vec<String>,
    pub terminal_paste: Shortcut,
    pub sync_layouts: bool,
    pub switch_after_replace: bool,
}

impl Default for System {
    fn default() -> Self {
        Self {
            backend: Backend::Auto,
            notify_errors: false,
            exclude_apps: vec![],
            terminal_apps: vec![],
            terminal_paste: Shortcut::CtrlShiftV,
            sync_layouts: true,
            switch_after_replace: true,
        }
    }
}

impl Default for Tuning {
    fn default() -> Self {
        Self {
            min_letter_hits: 3,
            max_selection_bytes: 1024 * 1024,
            paste: false,
            once: false,
            clipboard_delay_ms: 150,
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            system: System::default(),
            primary: "en".into(),
            layouts: vec!["en".into(), "ru".into()],
            tuning: Tuning::default(),
        }
    }
}

impl Config {
    pub fn read(create: bool) -> Result<String, Box<dyn std::error::Error>> {
        let dir = config_dir().ok_or("set HOME or XDG_CONFIG_HOME")?;
        let path = dir.join("config.toml");
        match fs::read_to_string(&path) {
            Ok(content) => Ok(content),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                let content = toml::to_string_pretty(&Self::default())?;
                if create {
                    fs::create_dir_all(dir)?;
                    let mut file = fs::File::create_new(path)?;
                    io::Write::write_all(&mut file, content.as_bytes())?;
                }
                Ok(content)
            }
            Err(e) => Err(format!("{}: {e}", path.display()).into()),
        }
    }

    pub fn parse(content: &str) -> Result<Self, Box<dyn std::error::Error>> {
        let path = config_dir()
            .ok_or("set HOME or XDG_CONFIG_HOME")?
            .join("config.toml");
        let table: toml::Table =
            toml::from_str(content).map_err(|e| format!("{}: {e}", path.display()))?;
        let legacy = !table.contains_key("system");
        let mut config: Self = table
            .try_into()
            .map_err(|e| format!("{}: {e}", path.display()))?;
        // Keep an existing custom cycle until the user opts into system layouts.
        if legacy && config.layouts != Self::default().layouts {
            config.system.sync_layouts = false;
        }
        if let Ok(val) = env::var("WAYFIX_MIN_LETTER_HITS")
            .or_else(|_| env::var("LAYOUT_SWITCHER_MIN_LETTER_HITS"))
        {
            config.tuning.min_letter_hits = val.parse()?;
        }
        if let Ok(val) = env::var("WAYFIX_MAX_SELECTION_BYTES")
            .or_else(|_| env::var("LAYOUT_SWITCHER_MAX_SELECTION_BYTES"))
        {
            config.tuning.max_selection_bytes = val.parse()?;
        }
        if let Ok(val) = env::var("WAYFIX_CLIPBOARD_DELAY_MS")
            .or_else(|_| env::var("LAYOUT_SWITCHER_CLIPBOARD_DELAY_MS"))
        {
            config.tuning.clipboard_delay_ms = val.parse()?;
        }
        Ok(config)
    }

    pub fn validate(&mut self, registry: &LayoutRegistry) -> Result<(), String> {
        let mut seen = std::collections::HashSet::new();
        self.layouts.retain(|name| {
            if !registry.contains(name) {
                eprintln!("skipping unknown layout {name:?}");
                return false;
            }
            seen.insert(name.clone())
        });
        if !self.layouts.contains(&self.primary) {
            return Err(format!("primary layout {:?} must be active", self.primary));
        }
        if self.layouts.len() < 2 {
            return Err("at least two distinct layouts are required".into());
        }
        if self.tuning.clipboard_delay_ms > 2000 {
            return Err("clipboard_delay_ms exceeds 2000 ms".into());
        }
        Ok(())
    }
}

pub fn config_dir() -> Option<PathBuf> {
    env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .map(|root| {
            let current = root.join("wayfix");
            let legacy = root.join("layout-switcher");
            if !current.exists() && legacy.is_dir() {
                legacy
            } else {
                current
            }
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_tuning_inherits_unspecified_defaults() {
        let tuning: Tuning = toml::from_str("min_letter_hits = 7").unwrap();
        assert_eq!(tuning.min_letter_hits, 7);
        assert_eq!(tuning.max_selection_bytes, 1_048_576);
        assert_eq!(tuning.clipboard_delay_ms, 150);
    }

    #[test]
    fn clipboard_delay_is_bounded() {
        let mut config = Config::default();
        let registry = LayoutRegistry::builtins();
        config.tuning.clipboard_delay_ms = 2000;
        config.validate(&registry).unwrap();
        config.tuning.clipboard_delay_ms += 1;
        assert!(config.validate(&registry).is_err());
    }

    #[test]
    fn skip_unknown_targets_and_duplicates_in_order() {
        let mut config: Config =
            toml::from_str("primary='en'\nlayouts=['en','typo','ru','en','de']").unwrap();
        let registry = LayoutRegistry::builtins();
        config.validate(&registry).unwrap();
        assert_eq!(config.layouts, ["en", "ru", "de"]);
        config.primary = "uk".into();
        assert!(config.validate(&registry).is_err());
        config.primary = "en".into();
        config.layouts = vec!["en".into(), "en".into()];
        assert!(config.validate(&registry).is_err());
    }
}

#[derive(Clone, Copy, Deserialize, Serialize, PartialEq, Debug)]
#[serde(rename_all = "kebab-case")]
pub enum Shortcut {
    CtrlV,
    CtrlShiftV,
}
