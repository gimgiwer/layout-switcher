use serde::Deserialize;
use std::collections::HashMap;
use std::fs;
use std::path::Path;

#[derive(Deserialize)]
struct LayoutData {
    name: String,
    keys: String,
}

struct Layout {
    keys: Vec<Option<char>>,
    char_to_idx: HashMap<char, usize>,
}

pub struct LayoutRegistry {
    layouts: HashMap<String, Layout>,
}

impl LayoutRegistry {
    pub fn load() -> Self {
        let mut registry = Self::builtins();
        if let Some(dir) = crate::config::config_dir() {
            registry.load_custom(&dir.join("layouts"));
        }
        registry
    }

    fn load_custom(&mut self, dir: &Path) {
        let entries = match fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return,
            Err(err) => {
                eprintln!("{}: {err}", dir.display());
                return;
            }
        };
        for entry in entries {
            let path = match entry {
                Ok(entry) => entry.path(),
                Err(err) => {
                    eprintln!("{}: {err}", dir.display());
                    continue;
                }
            };
            if path.extension().is_some_and(|ext| ext == "toml") {
                let result = fs::read_to_string(&path)
                    .map_err(|err| err.to_string())
                    .and_then(|content| self.parse_layout(&content));
                if let Err(err) = result {
                    eprintln!("skipping {}: {err}", path.display());
                }
            }
        }
    }

    pub(crate) fn builtins() -> Self {
        let mut registry = Self {
            layouts: HashMap::new(),
        };
        for content in [
            include_str!("../layouts/en.toml"),
            include_str!("../layouts/ru.toml"),
            include_str!("../layouts/uk.toml"),
            include_str!("../layouts/de.toml"),
            include_str!("../layouts/by.toml"),
            include_str!("../layouts/kz.toml"),
            include_str!("../layouts/dvorak.toml"),
            include_str!("../layouts/colemak.toml"),
        ] {
            registry
                .parse_layout(content)
                .expect("invalid built-in layout");
        }
        registry
    }

    fn parse_layout(&mut self, content: &str) -> Result<(), String> {
        let data = toml::from_str(content).map_err(|err| err.to_string())?;
        self.add_layout(data)
    }

    fn add_layout(&mut self, data: LayoutData) -> Result<(), String> {
        let keys: Vec<_> = data.keys.chars().map(Some).collect();
        if data.name.trim().is_empty() {
            return Err("empty layout name".into());
        }
        if keys.len() != 94 {
            return Err(format!("expected 94 keys, found {}", keys.len()));
        }
        self.insert(data.name, keys);
        Ok(())
    }

    pub fn ensure(&mut self, id: &str) -> bool {
        if self.contains(id) {
            return true;
        }
        if crate::xkb::code(id) != Some(id) {
            return false;
        }
        match crate::xkb::compile(id) {
            Ok(keys) => {
                self.insert(id.to_owned(), keys);
                true
            }
            Err(e) => {
                eprintln!("cannot load XKB layout {id}: {e}");
                false
            }
        }
    }

    fn insert(&mut self, name: String, keys: Vec<Option<char>>) {
        let mut char_to_idx = HashMap::new();
        for (idx, &c) in keys.iter().enumerate() {
            // Some layouts map multiple physical keys to the same character.
            if let Some(c) = c {
                char_to_idx.entry(c).or_insert(idx);
            }
        }
        self.layouts.insert(name, Layout { keys, char_to_idx });
    }

    pub fn contains(&self, name: &str) -> bool {
        self.layouts.contains_key(name)
    }

    pub fn translate_between(&self, text: &str, from_name: &str, to_name: &str) -> Option<String> {
        let from = self.layouts.get(from_name)?;
        let to = self.layouts.get(to_name)?;
        Some(
            text.chars()
                .map(|c| {
                    from.char_to_idx
                        .get(&c)
                        .and_then(|&idx| to.keys[idx])
                        .unwrap_or(c)
                })
                .collect(),
        )
    }

    #[cfg(test)]
    fn detect_source(
        &self,
        text: &str,
        active_names: &[String],
        min_hits: usize,
    ) -> Option<String> {
        self.detect_with_hint(text, active_names, min_hits, None)
    }

    pub fn detect_with_hint(
        &self,
        text: &str,
        active_names: &[String],
        min_hits: usize,
        active: Option<&str>,
    ) -> Option<String> {
        let mut best_name = None;
        let mut max_hits = 0;
        let mut ukrainian_i = None;
        for name in active_names {
            let Some(layout) = self.layouts.get(name) else {
                continue;
            };
            let markers = match name.as_str() {
                "uk" => "єЄїЇґҐ",
                "by" => "ўЎ",
                "kz" => "әӘғҒқҚңҢөӨұҰүҮһҺ",
                "de" => "ßäÄöÖüÜ",
                _ => "",
            };
            let mut hits = 0;
            for c in text.chars() {
                if !c.is_alphabetic() || !layout.char_to_idx.contains_key(&c) {
                    continue;
                }
                if markers.contains(c) {
                    return Some(name.clone());
                }
                // Belarusian and Kazakh also use і. Their specific markers win.
                if name == "uk" && matches!(c, 'і' | 'І') {
                    ukrainian_i = Some(name);
                }
                hits += 1;
            }
            if hits > max_hits || (hits > 0 && hits == max_hits && Some(name.as_str()) == active) {
                max_hits = hits;
                best_name = Some(name);
            }
        }
        ukrainian_i
            .or(best_name.filter(|_| max_hits >= min_hits))
            .cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_layouts_validity() {
        let active = vec![
            "en".to_string(),
            "ru".to_string(),
            "uk".to_string(),
            "de".to_string(),
            "by".to_string(),
            "kz".to_string(),
            "dvorak".to_string(),
            "colemak".to_string(),
        ];

        let registry = LayoutRegistry::builtins();

        for name in &active {
            let layout = registry.layouts.get(name).expect("missing layout");
            assert_eq!(
                layout.keys.len(),
                94,
                "layout {} must have exactly 94 chars",
                name
            );
        }
    }

    #[test]
    fn physical_keys_match_each_builtin_layout() {
        let registry = LayoutRegistry::builtins();
        for (name, input, expected) in [
            ("ru", "qwerty", "йцукен"),
            ("uk", "s]'", "іїє"),
            ("by", "ios", "шўы"),
            ("kz", "2345", "әіңғ"),
            ("de", "yz-", "zyß"),
            ("dvorak", "qwerty", "',.pyf"),
            ("colemak", "qwerty", "qwfpgj"),
        ] {
            assert_eq!(
                registry.translate_between(input, "en", name).as_deref(),
                Some(expected),
                "{name}"
            );
            assert_eq!(
                registry.translate_between(expected, name, "en").as_deref(),
                Some(input),
                "{name}"
            );
        }
    }

    #[test]
    fn test_translate_between() {
        let registry = LayoutRegistry::builtins();

        assert_eq!(
            registry
                .translate_between("ghbdtn? vbh!", "en", "ru")
                .as_deref(),
            Some("привет, мир!")
        );

        assert_eq!(
            registry
                .translate_between("привет, мир!", "ru", "en")
                .as_deref(),
            Some("ghbdtn? vbh!")
        );

        assert_eq!(
            registry.translate_between("xyz", "en", "de").as_deref(),
            Some("xzy")
        );
    }

    #[test]
    fn active_layout_cannot_match_punctuation_or_override_a_marker() {
        let registry = LayoutRegistry::builtins();
        let names = ["en".into(), "de".into()];
        assert_eq!(registry.detect_with_hint("?!", &names, 0, Some("de")), None);
        assert_eq!(
            registry
                .detect_with_hint("ß", &names, 100, Some("en"))
                .as_deref(),
            Some("de")
        );
    }

    #[test]
    fn test_detect_source() {
        let active = vec![
            "en".to_string(),
            "ru".to_string(),
            "uk".to_string(),
            "de".to_string(),
            "by".to_string(),
            "kz".to_string(),
        ];
        let registry = LayoutRegistry::builtins();

        assert_eq!(
            registry.detect_source("привет", &active, 3),
            Some("ru".to_string())
        );
        assert_eq!(
            registry.detect_source("привіт", &active, 3),
            Some("uk".to_string())
        );
        assert_eq!(
            registry.detect_source("straße", &active, 3),
            Some("de".to_string())
        );
        assert_eq!(
            registry.detect_source("ў", &active, 3),
            Some("by".to_string())
        );
        assert_eq!(
            registry.detect_source("ә", &active, 3),
            Some("kz".to_string())
        );

        assert_eq!(
            registry.detect_source("hello world", &active, 3),
            Some("en".to_string())
        );
        // Under threshold should return None
        assert_eq!(registry.detect_source("ab", &active, 3), None);
    }

    #[test]
    fn default_pair_respects_the_letter_threshold() {
        let active = ["en".into(), "ru".into()];
        let registry = LayoutRegistry::builtins();
        for sample in ["a", "я", "ab2!", "я.я!", "aaя", "123"] {
            assert_eq!(registry.detect_source(sample, &active, 3), None, "{sample}");
        }
        assert_eq!(
            registry.detect_source("aaa", &active, 3).as_deref(),
            Some("en")
        );
        assert_eq!(
            registry.detect_source("яяя", &active, 3).as_deref(),
            Some("ru")
        );
    }

    #[test]
    fn shared_i_is_a_ukrainian_marker_but_specific_markers_take_priority() {
        let active = ["uk".into(), "by".into(), "kz".into(), "ru".into()];
        let registry = LayoutRegistry::builtins();
        for (sample, expected) in [
            ("ї", "uk"),
            ("і", "uk"),
            ("І", "uk"),
            ("іўся", "by"),
            ("тілдерің", "kz"),
        ] {
            assert_eq!(
                registry.detect_source(sample, &active, 100).as_deref(),
                Some(expected),
                "{sample}"
            );
        }
    }

    #[test]
    fn kazakh_number_row_matches_xkb_in_both_directions() {
        let registry = LayoutRegistry::builtins();
        assert_eq!(
            registry.translate_between("89*(", "en", "kz").as_deref(),
            Some("үұҮҰ")
        );
        assert_eq!(
            registry.translate_between("үұҮҰ", "kz", "en").as_deref(),
            Some("89*(")
        );
    }

    #[test]
    fn malformed_key_counts_cannot_override_an_existing_layout() {
        let mut registry = LayoutRegistry::builtins();
        for count in [93, 95] {
            assert!(registry
                .add_layout(LayoutData {
                    name: "ru".into(),
                    keys: "я".repeat(count)
                })
                .is_err());
            assert_eq!(
                registry.translate_between("ghbdtn", "en", "ru").as_deref(),
                Some("привет")
            );
        }
    }

    #[test]
    fn coverage_prefers_more_matches_then_configuration_order() {
        let registry = LayoutRegistry::builtins();
        let active = ["de".into(), "en".into(), "ru".into()];
        assert_eq!(
            registry.detect_source("xyz", &active, 3).as_deref(),
            Some("de")
        );
        assert_eq!(
            registry.detect_source("abcмиря", &active, 3).as_deref(),
            Some("ru")
        );
        assert_eq!(registry.detect_source("і", &active, 1), None);
        assert_eq!(
            registry.detect_source("ß", &active, 3).as_deref(),
            Some("de")
        );
    }

    #[test]
    fn custom_layout_requires_a_name_and_a_valid_table() {
        let mut registry = LayoutRegistry::builtins();
        assert!(registry.parse_layout("name =").is_err());
        let data = include_str!("../layouts/ru.toml");
        assert!(registry.parse_layout(&data.replace("ru", " ")).is_err());
        registry
            .parse_layout(&data.replace("ru", "custom"))
            .unwrap();
        assert_eq!(
            registry
                .translate_between("ghbdtn 🦀", "en", "custom")
                .as_deref(),
            Some("привет 🦀")
        );
    }
}
