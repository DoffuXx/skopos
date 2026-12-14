use crate::theme;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub const MIN_SPLIT: u16 = 20;
pub const MAX_SPLIT: u16 = 80;

// What the app remembers between runs. Every field is optional so a missing or older file just means "default",
// and unknown keys are ignored so a newer version's file does not break an older one.
#[derive(Serialize, Deserialize, Default, Debug, PartialEq)]
#[serde(default)]
pub struct Settings {
    // A built-in theme name; a theme loaded from a file is the user's own config and is never overwritten.
    pub theme: Option<String>,
    pub split: Option<u16>,
    pub swapped: Option<bool>,
    pub stacked: Option<bool>,
    pub flow: Option<bool>,
    pub mouse: Option<bool>,
}

impl Settings {
    fn path() -> Option<PathBuf> {
        Some(theme::config_dir()?.join("state.toml"))
    }

    // A missing, unreadable or broken file is not an error: the app starts with its defaults.
    pub fn load() -> Self {
        Self::path()
            .and_then(|path| std::fs::read_to_string(path).ok())
            .and_then(|text| toml::from_str(&text).ok())
            .unwrap_or_default()
    }

    // Best effort: a read-only home must not stop the viewer.
    pub fn save(&self) {
        let Some(path) = Self::path() else {
            return;
        };
        let Ok(text) = toml::to_string(self) else {
            return;
        };
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        // Write beside the file and rename, so a crash mid-write cannot leave half a file behind.
        let tmp = path.with_extension("toml.tmp");
        if std::fs::write(&tmp, text).is_ok() {
            let _ = std::fs::rename(&tmp, &path);
        }
    }

    pub fn split(&self) -> u16 {
        self.split.unwrap_or(40).clamp(MIN_SPLIT, MAX_SPLIT)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_tolerates_partial_or_unknown_content() {
        let settings = Settings {
            theme: Some("nord".into()),
            split: Some(55),
            swapped: Some(true),
            stacked: Some(false),
            flow: Some(false),
            mouse: Some(false),
        };
        let text = toml::to_string(&settings).unwrap();
        assert_eq!(toml::from_str::<Settings>(&text).unwrap(), settings);
        let partial: Settings = toml::from_str("theme = \"dracula\"\nfuture_key = 1").unwrap();
        assert_eq!(partial.theme.as_deref(), Some("dracula"));
        assert_eq!(partial.split, None);
        assert!(toml::from_str::<Settings>("this is { not toml").is_err());
    }

    #[test]
    fn a_hand_edited_split_stays_usable() {
        assert_eq!(
            Settings {
                split: Some(5),
                ..Default::default()
            }
            .split(),
            MIN_SPLIT
        );
        assert_eq!(
            Settings {
                split: Some(99),
                ..Default::default()
            }
            .split(),
            MAX_SPLIT
        );
        assert_eq!(Settings::default().split(), 40);
    }
}
