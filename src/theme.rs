use ratatui::style::Color;
use serde::Deserialize;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    pub fn color(self) -> Color {
        Color::Rgb(self.0, self.1, self.2)
    }

    fn parse(text: &str) -> Result<Self, String> {
        let bad = || format!("{text:?} is not a color; use #rrggbb");
        let hex = text.strip_prefix('#').ok_or_else(bad)?;
        if hex.len() != 6 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(bad());
        }
        let n = u32::from_str_radix(hex, 16).map_err(|_| bad())?;
        Ok(rgb(n))
    }
}

const fn rgb(hex: u32) -> Rgb {
    Rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

// One palette drives both the UI and the code highlighting, so a theme recolors everything at once.
#[derive(Clone, Debug)]
pub struct Theme {
    // None keeps the terminal's own background.
    pub bg: Option<Rgb>,
    pub fg: Rgb,
    pub dim: Rgb,
    pub red: Rgb,
    pub green: Rgb,
    pub yellow: Rgb,
    pub blue: Rgb,
    pub purple: Rgb,
    pub aqua: Rgb,
    pub orange: Rgb,
    pub selection: Rgb,
}

// Base16 Ocean, which the highlighter used before themes existed.
impl Default for Theme {
    fn default() -> Self {
        Self {
            bg: None,
            fg: rgb(0xc0c5ce),
            dim: rgb(0x65737e),
            red: rgb(0xbf616a),
            green: rgb(0xa3be8c),
            yellow: rgb(0xebcb8b),
            blue: rgb(0x8fa1b3),
            purple: rgb(0xb48ead),
            aqua: rgb(0x96b5b4),
            orange: rgb(0xd08770),
            selection: rgb(0x4f5b66),
        }
    }
}

impl Theme {
    pub fn gruvbox() -> Self {
        Self {
            bg: Some(rgb(0x282828)),
            fg: rgb(0xebdbb2),
            dim: rgb(0x928374),
            red: rgb(0xfb4934),
            green: rgb(0xb8bb26),
            yellow: rgb(0xfabd2f),
            blue: rgb(0x83a598),
            purple: rgb(0xd3869b),
            aqua: rgb(0x8ec07c),
            orange: rgb(0xfe8019),
            selection: rgb(0x504945),
        }
    }

    pub fn builtin(name: &str) -> Option<Self> {
        match name {
            "default" => Some(Self::default()),
            "gruvbox" => Some(Self::gruvbox()),
            _ => None,
        }
    }

    // A name picks a built-in, anything else is a TOML file. With no choice, the user's config file wins if present.
    pub fn load(choice: Option<&str>) -> Result<Self, String> {
        if let Some(choice) = choice {
            return match Self::builtin(choice) {
                Some(theme) => Ok(theme),
                None => Self::from_file(Path::new(choice)),
            };
        }
        match config_path() {
            Some(path) if path.is_file() => Self::from_file(&path),
            _ => Ok(Self::default()),
        }
    }

    fn from_file(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| format!("cannot read theme {}: {e}", path.display()))?;
        Self::from_toml(&text).map_err(|e| format!("theme {}: {e}", path.display()))
    }

    fn from_toml(text: &str) -> Result<Self, String> {
        let file: ThemeFile = toml::from_str(text).map_err(|e| e.to_string())?;
        let mut theme = match file.base.as_deref() {
            Some(name) => Self::builtin(name)
                .ok_or_else(|| format!("unknown base {name:?}; use default or gruvbox"))?,
            None => Self::default(),
        };
        // "none" gives back the terminal's own background.
        if let Some(bg) = &file.bg {
            theme.bg = if bg == "none" {
                None
            } else {
                Some(Rgb::parse(bg).map_err(|e| format!("bg: {e}"))?)
            };
        }
        let slots = [
            ("fg", &file.fg, &mut theme.fg),
            ("dim", &file.dim, &mut theme.dim),
            ("red", &file.red, &mut theme.red),
            ("green", &file.green, &mut theme.green),
            ("yellow", &file.yellow, &mut theme.yellow),
            ("blue", &file.blue, &mut theme.blue),
            ("purple", &file.purple, &mut theme.purple),
            ("aqua", &file.aqua, &mut theme.aqua),
            ("orange", &file.orange, &mut theme.orange),
            ("selection", &file.selection, &mut theme.selection),
        ];
        for (key, value, slot) in slots {
            if let Some(value) = value {
                *slot = Rgb::parse(value).map_err(|e| format!("{key}: {e}"))?;
            }
        }
        Ok(theme)
    }
}

// Unknown keys are rejected so a typo does not silently do nothing.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ThemeFile {
    base: Option<String>,
    bg: Option<String>,
    fg: Option<String>,
    dim: Option<String>,
    red: Option<String>,
    green: Option<String>,
    yellow: Option<String>,
    blue: Option<String>,
    purple: Option<String>,
    aqua: Option<String>,
    orange: Option<String>,
    selection: Option<String>,
}

fn config_path() -> Option<PathBuf> {
    let base = match std::env::var_os("XDG_CONFIG_HOME") {
        Some(dir) if !dir.is_empty() => PathBuf::from(dir),
        _ => PathBuf::from(std::env::var_os("HOME")?).join(".config"),
    };
    Some(base.join("skopos/theme.toml"))
}

#[cfg(test)]
mod tests {
    use super::{Rgb, Theme};

    #[test]
    fn parses_hex_colors() {
        assert_eq!(Rgb::parse("#fb4934"), Ok(Rgb(0xfb, 0x49, 0x34)));
        assert!(Rgb::parse("fb4934").is_err());
        assert!(Rgb::parse("#fb49").is_err());
        assert!(Rgb::parse("#+12345").is_err());
    }

    #[test]
    fn custom_theme_overrides_its_base() {
        let theme =
            Theme::from_toml("base = \"gruvbox\"\nred = \"#ff0000\"\nbg = \"none\"").unwrap();
        assert_eq!(theme.red, Rgb(255, 0, 0));
        assert_eq!(theme.green, Theme::gruvbox().green);
        assert_eq!(theme.bg, None);
    }

    #[test]
    fn rejects_typos_and_bad_values() {
        assert!(Theme::from_toml("gren = \"#00ff00\"").is_err());
        assert!(Theme::from_toml("green = \"lime\"").is_err());
        assert!(Theme::from_toml("base = \"solarized\"").is_err());
    }

    #[test]
    fn builtin_names_resolve() {
        assert!(Theme::load(Some("gruvbox")).is_ok());
        assert!(Theme::load(Some("/no/such/theme.toml")).is_err());
    }
}
