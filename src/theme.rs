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
#[derive(Clone, Debug, PartialEq)]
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

    // Order is the order the `t` key cycles through.
    pub const NAMES: [&str; 9] = [
        "default",
        "gruvbox",
        "nord",
        "dracula",
        "tokyo-night",
        "catppuccin",
        "solarized-dark",
        "solarized-light",
        "one-dark",
    ];

    pub fn builtin(name: &str) -> Option<Self> {
        Some(match name {
            "default" => Self::default(),
            "gruvbox" => Self::gruvbox(),
            "nord" => Self::palette(
                0x2e3440,
                0xd8dee9,
                0x616e88,
                [
                    0xbf616a, 0xa3be8c, 0xebcb8b, 0x81a1c1, 0xb48ead, 0x8fbcbb, 0xd08770,
                ],
                0x434c5e,
            ),
            "dracula" => Self::palette(
                0x282a36,
                0xf8f8f2,
                0x6272a4,
                [
                    0xff5555, 0x50fa7b, 0xf1fa8c, 0xbd93f9, 0xff79c6, 0x8be9fd, 0xffb86c,
                ],
                0x44475a,
            ),
            "tokyo-night" => Self::palette(
                0x1a1b26,
                0xc0caf5,
                0x565f89,
                [
                    0xf7768e, 0x9ece6a, 0xe0af68, 0x7aa2f7, 0xbb9af7, 0x7dcfff, 0xff9e64,
                ],
                0x283457,
            ),
            "catppuccin" => Self::palette(
                0x1e1e2e,
                0xcdd6f4,
                0x6c7086,
                [
                    0xf38ba8, 0xa6e3a1, 0xf9e2af, 0x89b4fa, 0xcba6f7, 0x94e2d5, 0xfab387,
                ],
                0x45475a,
            ),
            "solarized-dark" => Self::palette(
                0x002b36,
                0x839496,
                0x586e75,
                [
                    0xdc322f, 0x859900, 0xb58900, 0x268bd2, 0x6c71c4, 0x2aa198, 0xcb4b16,
                ],
                0x073642,
            ),
            "solarized-light" => Self::palette(
                0xfdf6e3,
                0x657b83,
                0x93a1a1,
                [
                    0xdc322f, 0x859900, 0xb58900, 0x268bd2, 0x6c71c4, 0x2aa198, 0xcb4b16,
                ],
                0xeee8d5,
            ),
            "one-dark" => Self::palette(
                0x282c34,
                0xabb2bf,
                0x5c6370,
                [
                    0xe06c75, 0x98c379, 0xe5c07b, 0x61afef, 0xc678dd, 0x56b6c2, 0xd19a66,
                ],
                0x3e4451,
            ),
            _ => return None,
        })
    }

    // accents: red, green, yellow, blue, purple, aqua, orange.
    fn palette(bg: u32, fg: u32, dim: u32, accents: [u32; 7], selection: u32) -> Self {
        let [red, green, yellow, blue, purple, aqua, orange] = accents.map(rgb);
        Self {
            bg: Some(rgb(bg)),
            fg: rgb(fg),
            dim: rgb(dim),
            red,
            green,
            yellow,
            blue,
            purple,
            aqua,
            orange,
            selection: rgb(selection),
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
            Some(name) => Self::builtin(name).ok_or_else(|| {
                format!(
                    "unknown base {name:?}; use one of {}",
                    Self::NAMES.join(", ")
                )
            })?,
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

// ~/.config/skopos (or $XDG_CONFIG_HOME/skopos): where the theme file and the remembered settings live.
pub fn config_dir() -> Option<PathBuf> {
    let base = match std::env::var_os("XDG_CONFIG_HOME") {
        Some(dir) if !dir.is_empty() => PathBuf::from(dir),
        _ => PathBuf::from(std::env::var_os("HOME")?).join(".config"),
    };
    Some(base.join("skopos"))
}

fn config_path() -> Option<PathBuf> {
    Some(config_dir()?.join("theme.toml"))
}

// A theme.toml is the user's own choice, so a remembered built-in theme must not override it.
pub fn has_config_theme() -> bool {
    config_path().is_some_and(|path| path.is_file())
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
    fn every_listed_theme_exists_and_stays_readable() {
        for name in Theme::NAMES {
            let theme =
                Theme::builtin(name).unwrap_or_else(|| panic!("{name} is listed but missing"));
            assert_ne!(
                Some(theme.fg),
                theme.bg,
                "{name}: text on its own background"
            );
            assert_ne!(theme.selection, theme.fg, "{name}: selection hides text");
        }
        assert!(Theme::builtin("nope").is_none());
    }

    #[test]
    fn builtin_names_resolve() {
        assert!(Theme::load(Some("gruvbox")).is_ok());
        assert!(Theme::load(Some("/no/such/theme.toml")).is_err());
    }
}
