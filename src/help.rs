use crate::{
    style::{self, Tone, centered},
    ui::Look,
};
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::{
    Frame,
    layout::Rect,
    text::{Line, Span},
    widgets::{Clear, Paragraph},
};

const SECTIONS: &[(&str, &[(&str, &str)])] = &[
    (
        "Command list",
        &[
            ("j / k   ↑ / ↓", "select a row"),
            ("enter", "open the details view"),
            ("J / K   PgDn / PgUp", "scroll the output pane"),
            ("g / G", "first row / follow the newest"),
            ("f", "toggle follow"),
            (
                "/",
                "filter the list: words match the tool, summary or state (failed, blocked)",
            ),
            (
                "h / l",
                "collapse / expand a subagent's calls or a run of one tool (×12)",
            ),
            ("e / E", "next / previous failed or blocked call"),
            ("!", "list every failed, blocked or interrupted call"),
            ("[ ]   s   o", "resize the panes, swap them, stack them"),
        ],
    ),
    (
        "Details view",
        &[
            ("j / k   J / K", "scroll a line / a page"),
            ("g / G", "top / bottom"),
            ("/", "search the output; enter jumps to the first match"),
            ("n / N", "next / previous match"),
            ("e / E", "next / previous error line"),
            ("a", "ask Claude about the call"),
            ("esc", "clear the search, then go back"),
        ],
    ),
    (
        "Anywhere",
        &[
            ("y", "copy the output to the clipboard"),
            ("Y", "copy the whole turn as a Markdown log"),
            (":", "command palette: find any action by name"),
            ("i", "session stats: tokens per model, heaviest turns"),
            ("u", "jump to the turn that used the most tokens"),
            ("p", "pick a chat; it opens in a new tab"),
            ("L / H   w", "next / previous tab, close the tab"),
            ("tab / shift+tab", "next older / newer chat"),
            ("t", "cycle the themes"),
            ("v", "switch the flow view (pipelines, CI) on or off"),
            ("m", "mouse on or off (off lets the terminal select text)"),
            ("?", "this help"),
            ("q", "quit"),
        ],
    ),
    (
        "Mouse",
        &[
            ("click", "select a row; click it again to open its details"),
            ("wheel", "scroll whatever the pointer is over"),
            ("click a popup row", "choose it, like enter"),
        ],
    ),
];

const KEY_WIDTH: usize = 22;

pub struct Help {
    scroll: u16,
    popup: Rect,
    // A popup with its own title and lines (the session stats) instead of the key list.
    custom: Option<(String, Vec<Line<'static>>)>,
}

impl Help {
    pub fn new() -> Self {
        Self {
            scroll: 0,
            popup: Rect::default(),
            custom: None,
        }
    }

    pub fn with(title: &str, lines: Vec<Line<'static>>) -> Self {
        Self {
            custom: Some((title.to_string(), lines)),
            ..Self::new()
        }
    }

    // True when the help should close.
    pub fn key(&mut self, key: KeyEvent) -> bool {
        match key.code {
            KeyCode::Esc | KeyCode::Char('q' | '?' | 'i') | KeyCode::Enter => return true,
            KeyCode::Down | KeyCode::Char('j') => self.scroll = self.scroll.saturating_add(1),
            KeyCode::Up | KeyCode::Char('k') => self.scroll = self.scroll.saturating_sub(1),
            KeyCode::PageDown => self.scroll = self.scroll.saturating_add(10),
            KeyCode::PageUp => self.scroll = self.scroll.saturating_sub(10),
            KeyCode::Char('g') | KeyCode::Home => self.scroll = 0,
            _ => {}
        }
        false
    }

    pub fn scroll_by(&mut self, delta: i16) {
        self.scroll = self.scroll.saturating_add_signed(delta);
    }

    pub fn contains(&self, col: u16, row: u16) -> bool {
        crate::picker::contains(self.popup, col, row)
    }

    pub fn draw(&mut self, frame: &mut Frame, area: Rect, look: &Look) {
        let t = &look.theme;
        let mut lines: Vec<Line> = Vec::new();
        let mut title = " keys ".to_string();
        if let Some((name, body)) = &self.custom {
            lines = body.clone();
            title = format!(" {name} ");
        }
        for (title, keys) in SECTIONS.iter().filter(|_| self.custom.is_none()) {
            if !lines.is_empty() {
                lines.push(Line::raw(""));
            }
            lines.push(Line::styled(title.to_string(), style::heading(t)));
            for (key, what) in *keys {
                lines.push(Line::from(vec![
                    Span::styled(format!("  {key:<KEY_WIDTH$}"), style::tone(t, Tone::Key)),
                    Span::raw(what.to_string()),
                ]));
            }
        }
        let popup = centered(area, 84, lines.len() as u16 + 2);
        self.popup = popup;
        frame.render_widget(Clear, popup);
        let block = style::popup(t, title, Tone::Accent, "j/k scroll · esc close");
        let inner = block.inner(popup);
        // Scrolling stops when the last line is in view.
        let max = (lines.len() as u16).saturating_sub(inner.height);
        self.scroll = self.scroll.min(max);
        frame.render_widget(
            Paragraph::new(lines).scroll((self.scroll, 0)).block(block),
            popup,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_key_column_fits_and_the_sections_are_not_empty() {
        for (title, keys) in SECTIONS {
            assert!(!keys.is_empty(), "{title}");
            for (key, what) in *keys {
                assert!(
                    key.chars().count() <= KEY_WIDTH,
                    "{key:?} overflows the key column"
                );
                assert!(!what.is_empty());
            }
        }
    }

    #[test]
    fn closes_on_esc_and_scrolls_with_j_and_k() {
        let mut help = Help::new();
        let press = |h: &mut Help, c| h.key(KeyEvent::new(c, crossterm::event::KeyModifiers::NONE));
        assert!(!press(&mut help, KeyCode::Char('j')));
        assert_eq!(help.scroll, 1);
        assert!(!press(&mut help, KeyCode::Char('k')));
        assert!(!press(&mut help, KeyCode::Char('k')));
        assert_eq!(help.scroll, 0);
        assert!(press(&mut help, KeyCode::Esc));
    }
}
