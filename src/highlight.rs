use crate::theme::{Rgb, Theme};
use ratatui::{
    style::{Color, Modifier, Style},
    text::{Line, Span},
};
use syntect::{
    easy::HighlightLines,
    highlighting::{
        Color as SyntaxColor, FontStyle, ScopeSelectors, StyleModifier, Theme as SyntaxTheme,
        ThemeItem, ThemeSettings,
    },
    parsing::{SyntaxReference, SyntaxSet},
    util::LinesWithEndings,
};

pub struct Highlighter {
    syntaxes: SyntaxSet,
    theme: SyntaxTheme,
}

impl Highlighter {
    pub fn new(theme: &Theme) -> Self {
        Self {
            syntaxes: SyntaxSet::load_defaults_newlines(),
            theme: syntax_theme(theme),
        }
    }

    pub fn by_extension(&self, ext: &str) -> Option<&SyntaxReference> {
        // The bundled syntaxes have no TypeScript or Vue; JS and HTML are the closest.
        let ext = match ext {
            "ts" | "tsx" | "jsx" | "mjs" | "cjs" => "js",
            "vue" => "html",
            other => other,
        };
        self.syntaxes.find_syntax_by_extension(ext)
    }

    // Fence labels like "rust" or "ts" are names or extensions, depending on the author.
    pub fn by_token(&self, token: &str) -> Option<&SyntaxReference> {
        self.by_extension(token)
            .or_else(|| self.syntaxes.find_syntax_by_token(token))
    }

    // Plain command output stays unhighlighted; only diffs and self-describing text (shebang, <?php, <?xml) qualify.
    pub fn detect(&self, text: &str) -> Option<&SyntaxReference> {
        if text
            .lines()
            .any(|l| l.starts_with("diff --git") || l.starts_with("@@ "))
        {
            return self.by_extension("diff");
        }
        self.syntaxes
            .find_syntax_by_first_line(text.lines().next()?)
    }

    pub fn lines(&self, text: &str, syntax: &SyntaxReference) -> Vec<Line<'static>> {
        let mut highlighter = HighlightLines::new(syntax, &self.theme);
        LinesWithEndings::from(text)
            .map(|line| {
                let plain = line.trim_end_matches('\n');
                match highlighter.highlight_line(line, &self.syntaxes) {
                    Ok(regions) => Line::from(
                        regions
                            .into_iter()
                            .map(|(style, piece)| {
                                Span::styled(
                                    piece.trim_end_matches('\n').to_string(),
                                    convert(style),
                                )
                            })
                            .collect::<Vec<_>>(),
                    ),
                    Err(_) => Line::raw(plain.to_string()),
                }
            })
            .collect()
    }
}

// Foreground and bold only; theme backgrounds would clash with the terminal's own.
fn convert(style: syntect::highlighting::Style) -> Style {
    let fg = style.foreground;
    let mut out = Style::new().fg(Color::Rgb(fg.r, fg.g, fg.b));
    if style.font_style.contains(FontStyle::BOLD) {
        out = out.add_modifier(Modifier::BOLD);
    }
    out
}

// TextMate scope selectors mapped onto the palette; the most specific selector wins.
fn syntax_theme(t: &Theme) -> SyntaxTheme {
    let color = |c: Rgb| SyntaxColor {
        r: c.0,
        g: c.1,
        b: c.2,
        a: 255,
    };
    let rules: [(&str, Rgb, bool); 19] = [
        ("comment", t.dim, false),
        ("string", t.green, false),
        ("constant.character.escape", t.orange, false),
        (
            "constant.numeric, constant.language, constant.other",
            t.purple,
            false,
        ),
        ("keyword, storage", t.red, false),
        ("keyword.operator", t.orange, false),
        (
            "entity.name.function, support.function, meta.function-call",
            t.blue,
            false,
        ),
        (
            "entity.name.type, entity.name.class, support.class, support.type, storage.type",
            t.yellow,
            false,
        ),
        ("variable", t.blue, false),
        ("variable.language", t.purple, false),
        ("entity.name.tag", t.red, false),
        ("entity.other.attribute-name", t.yellow, false),
        ("markup.inserted, meta.diff.header.to-file", t.green, false),
        ("markup.deleted, meta.diff.header.from-file", t.red, false),
        (
            "meta.diff.range, meta.diff.index, meta.separator",
            t.aqua,
            false,
        ),
        ("markup.heading", t.yellow, true),
        ("markup.bold", t.fg, true),
        ("punctuation.definition.comment", t.dim, false),
        ("invalid", t.red, false),
    ];
    SyntaxTheme {
        name: None,
        author: None,
        settings: ThemeSettings {
            foreground: Some(color(t.fg)),
            ..ThemeSettings::default()
        },
        scopes: rules
            .into_iter()
            .map(|(selector, rgb, bold)| ThemeItem {
                scope: selector
                    .parse::<ScopeSelectors>()
                    .expect("built-in scope selector"),
                style: StyleModifier {
                    foreground: Some(color(rgb)),
                    background: None,
                    font_style: bold.then_some(FontStyle::BOLD),
                },
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::Highlighter;
    use crate::theme::Theme;

    #[test]
    fn highlights_and_keeps_text_intact() {
        let hl = Highlighter::new(&Theme::default());
        let code = "<?php\n$a = 1;\necho \"hi\";\n";
        let lines = hl.lines(code, hl.by_extension("php").unwrap());
        let rebuilt: Vec<String> = lines
            .iter()
            .map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect())
            .collect();
        assert_eq!(rebuilt, vec!["<?php", "$a = 1;", "echo \"hi\";"]);
        assert!(lines[1].spans.len() > 1, "expected several styled tokens");
    }

    #[test]
    fn maps_ts_and_detects_diff() {
        let hl = Highlighter::new(&Theme::default());
        assert!(hl.by_extension("tsx").is_some());
        assert_eq!(hl.detect("diff --git a/x b/x\n+1").unwrap().name, "Diff");
        assert!(hl.detect("plain output\nmore").is_none());
    }
}
