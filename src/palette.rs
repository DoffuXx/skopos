use crate::{picker::centered, ui::Look};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Clear, List, ListItem, ListState, Paragraph},
};

// What the palette can run: a label and the key that does it.
const ACTIONS: &[(&str, char)] = &[
    ("Pick a chat", 'p'),
    ("Session stats and heaviest turns", 'i'),
    ("Jump to the turn that used the most tokens", 'u'),
    ("List failed, blocked and interrupted calls", '!'),
    ("Next failed call", 'e'),
    ("Previous failed call", 'E'),
    ("Follow the newest call", 'G'),
    ("Toggle follow", 'f'),
    ("Cycle the themes", 't'),
    ("Flow view on or off", 'v'),
    ("Mouse on or off", 'm'),
    ("Swap the panes", 's'),
    ("Stack the panes", 'o'),
    ("Copy the output", 'y'),
    ("Keys", '?'),
    ("Quit", 'q'),
];

pub enum Outcome {
    Stay,
    Close,
    Run(char),
}

#[derive(Default)]
pub struct Palette {
    query: String,
    selected: usize,
}

impl Palette {
    fn matching(&self) -> Vec<&'static (&'static str, char)> {
        let query = self.query.to_lowercase();
        ACTIONS
            .iter()
            .filter(|(label, _)| {
                query
                    .split_whitespace()
                    .all(|w| label.to_lowercase().contains(w))
            })
            .collect()
    }

    pub fn key(&mut self, key: KeyEvent) -> Outcome {
        let count = self.matching().len();
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Esc => return Outcome::Close,
            KeyCode::Enter => {
                if let Some((_, c)) = self.matching().get(self.selected) {
                    return Outcome::Run(*c);
                }
            }
            KeyCode::Down | KeyCode::Tab => {
                self.selected = (self.selected + 1).min(count.saturating_sub(1))
            }
            KeyCode::Up | KeyCode::BackTab => self.selected = self.selected.saturating_sub(1),
            KeyCode::Backspace => {
                self.query.pop();
                self.selected = 0;
            }
            KeyCode::Char(c) if !ctrl => {
                self.query.push(c);
                self.selected = 0;
            }
            _ => {}
        }
        Outcome::Stay
    }

    pub fn draw(&self, frame: &mut Frame, area: Rect, look: &Look) {
        let t = &look.theme;
        let found = self.matching();
        let popup = centered(area, 56, found.len() as u16 + 4);
        frame.render_widget(Clear, popup);
        let block = Block::bordered()
            .border_style(Style::new().fg(t.aqua.color()))
            .title(" commands ")
            .title_bottom(" type to filter · enter run · esc close ");
        let inner = block.inner(popup);
        frame.render_widget(block, popup);
        let [input, list] =
            Layout::vertical([Constraint::Length(1), Constraint::Min(0)]).areas(inner);
        frame.render_widget(
            Paragraph::new(format!(": {}▏", self.query)).style(Style::new().fg(t.yellow.color())),
            input,
        );
        let items: Vec<ListItem> = found
            .iter()
            .map(|(label, key)| {
                ListItem::new(Line::from(vec![
                    Span::styled(format!(" {key:<3}"), Style::new().fg(t.yellow.color())),
                    Span::raw(label.to_string()),
                ]))
            })
            .collect();
        let mut state = ListState::default();
        state.select((!items.is_empty()).then_some(self.selected.min(items.len() - 1)));
        frame.render_stateful_widget(
            List::new(items).highlight_style(
                Style::new()
                    .bg(t.selection.color())
                    .add_modifier(Modifier::BOLD),
            ),
            list,
            &mut state,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(p: &mut Palette, code: KeyCode) -> Outcome {
        p.key(KeyEvent::new(code, KeyModifiers::NONE))
    }

    #[test]
    fn typing_filters_and_enter_runs_the_chosen_action() {
        let mut p = Palette::default();
        for c in "turn".chars() {
            press(&mut p, KeyCode::Char(c));
        }
        assert!(matches!(press(&mut p, KeyCode::Enter), Outcome::Run('i')));
        press(&mut p, KeyCode::Down);
        assert!(matches!(press(&mut p, KeyCode::Enter), Outcome::Run('u')));
        assert!(matches!(press(&mut p, KeyCode::Esc), Outcome::Close));
    }

    #[test]
    fn no_match_runs_nothing() {
        let mut p = Palette::default();
        for c in "zzz".chars() {
            press(&mut p, KeyCode::Char(c));
        }
        assert!(matches!(press(&mut p, KeyCode::Enter), Outcome::Stay));
    }
}
