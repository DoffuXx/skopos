use ratatui::{
    style::{Color, Modifier, Style},
    text::{Line, Span},
};
use syntect::{
    easy::HighlightLines,
    highlighting::{FontStyle, Theme, ThemeSet},
    parsing::{SyntaxReference, SyntaxSet},
    util::LinesWithEndings,
};

pub struct Highlighter {
    syntaxes: SyntaxSet,
    theme: Theme,
}

impl Highlighter {
    pub fn new() -> Self {
        let mut themes = ThemeSet::load_defaults();
        Self {
            syntaxes: SyntaxSet::load_defaults_newlines(),
            theme: themes
                .themes
                .remove("base16-ocean.dark")
                .unwrap_or_default(),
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

#[cfg(test)]
mod tests {
    use super::Highlighter;

    #[test]
    fn highlights_and_keeps_text_intact() {
        let hl = Highlighter::new();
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
        let hl = Highlighter::new();
        assert!(hl.by_extension("tsx").is_some());
        assert_eq!(hl.detect("diff --git a/x b/x\n+1").unwrap().name, "Diff");
        assert!(hl.detect("plain output\nmore").is_none());
    }
}
