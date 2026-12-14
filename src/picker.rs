use crate::{
    tail::{self, Session},
    ui::Look,
};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Clear, List, ListItem, ListState, Paragraph},
};
use std::{
    path::{Path, PathBuf},
    time::SystemTime,
};
use unicode_width::UnicodeWidthChar;

// Describing a session reads two chunks of its file, so only the newest ones are listed.
const MAX_SESSIONS: usize = 200;
const PAGE: usize = 10;
const PROJECT_WIDTH: usize = 16;
const AGE_WIDTH: usize = 4;

struct Entry {
    path: PathBuf,
    project: String,
    label: String,
    age: String,
    // Lowercase project + label, matched against every word the user types.
    haystack: String,
}

pub enum Outcome {
    Stay,
    Close,
    Open(PathBuf),
}

pub struct Picker {
    // Where the popup and its list were last drawn, for mouse hit-testing.
    popup: Rect,
    list_area: Rect,
    entries: Vec<Entry>,
    query: String,
    selected: usize,
    state: ListState,
    current: PathBuf,
}

impl Picker {
    pub fn open(current: &Path) -> Self {
        let entries: Vec<Entry> = tail::sessions()
            .into_iter()
            .take(MAX_SESSIONS)
            .map(entry)
            .collect();
        let selected = entries.iter().position(|e| e.path == current).unwrap_or(0);
        Self {
            popup: Rect::default(),
            list_area: Rect::default(),
            entries,
            query: String::new(),
            selected,
            state: ListState::default(),
            current: current.to_path_buf(),
        }
    }

    fn visible(&self) -> Vec<&Entry> {
        matching(&self.entries, &self.query)
    }

    pub fn key(&mut self, key: KeyEvent) -> Outcome {
        let count = self.visible().len();
        let last = count.saturating_sub(1);
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Esc => return Outcome::Close,
            KeyCode::Enter => {
                if let Some(entry) = self.visible().get(self.selected) {
                    return Outcome::Open(entry.path.clone());
                }
            }
            KeyCode::Down | KeyCode::Tab => self.selected = (self.selected + 1).min(last),
            KeyCode::Up | KeyCode::BackTab => self.selected = self.selected.saturating_sub(1),
            KeyCode::Char('n') if ctrl => self.selected = (self.selected + 1).min(last),
            KeyCode::Char('p') if ctrl => self.selected = self.selected.saturating_sub(1),
            KeyCode::PageDown => self.selected = (self.selected + PAGE).min(last),
            KeyCode::PageUp => self.selected = self.selected.saturating_sub(PAGE),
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

    // A click on a chat opens it; a click outside the popup closes it.
    pub fn click(&mut self, col: u16, row: u16) -> Outcome {
        if !contains(self.popup, col, row) {
            return Outcome::Close;
        }
        if contains(self.list_area, col, row) {
            let index = self.state.offset() + usize::from(row - self.list_area.y);
            if index < self.visible().len() {
                self.selected = index;
                return self.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
            }
        }
        Outcome::Stay
    }

    pub fn scroll(&mut self, delta: isize) {
        let last = self.visible().len().saturating_sub(1);
        self.selected = self.selected.saturating_add_signed(delta).min(last);
    }

    pub fn draw(&mut self, frame: &mut Frame, area: Rect, look: &Look) {
        let t = &look.theme;
        let popup = centered(area, 110, 30);
        self.popup = popup;
        frame.render_widget(Clear, popup);
        let visible = matching(&self.entries, &self.query);
        let title = format!(" chats · {}/{} ", visible.len(), self.entries.len());
        let block = Block::bordered()
            .border_style(Style::new().fg(t.aqua.color()))
            .title(title)
            .title_bottom(" type to search · ↑/↓ move · enter open · esc close ");
        let inner = block.inner(popup);
        frame.render_widget(block, popup);
        let [input, list] =
            Layout::vertical([Constraint::Length(1), Constraint::Min(0)]).areas(inner);
        frame.render_widget(
            Paragraph::new(format!("search › {}▏", self.query))
                .style(Style::new().fg(t.yellow.color())),
            input,
        );

        let label_width =
            usize::from(list.width).saturating_sub(2 + AGE_WIDTH + 1 + PROJECT_WIDTH + 1);
        let items: Vec<ListItem> = visible
            .iter()
            .map(|e| {
                let marker = if e.path == self.current { "● " } else { "  " };
                ListItem::new(Line::from(vec![
                    Span::styled(marker, Style::new().fg(t.green.color())),
                    Span::styled(
                        format!("{:>AGE_WIDTH$} ", e.age),
                        Style::new().add_modifier(Modifier::DIM),
                    ),
                    Span::styled(
                        format!("{} ", fit(&e.project, PROJECT_WIDTH)),
                        Style::new().fg(t.aqua.color()),
                    ),
                    Span::raw(fit(&e.label, label_width)),
                ]))
            })
            .collect();
        self.selected = self.selected.min(items.len().saturating_sub(1));
        self.state
            .select((!items.is_empty()).then_some(self.selected));
        let list_widget = List::new(items).highlight_style(
            Style::new()
                .bg(t.selection.color())
                .add_modifier(Modifier::BOLD),
        );
        self.list_area = list;
        frame.render_stateful_widget(list_widget, list, &mut self.state);
        if visible.is_empty() {
            frame.render_widget(
                Paragraph::new("no chat matches").style(Style::new().add_modifier(Modifier::DIM)),
                list,
            );
        }
    }
}

// Every typed word must appear somewhere in the project or the title.
fn matching<'a>(entries: &'a [Entry], query: &str) -> Vec<&'a Entry> {
    let query = query.to_lowercase();
    entries
        .iter()
        .filter(|e| query.split_whitespace().all(|w| e.haystack.contains(w)))
        .collect()
}

fn entry(session: Session) -> Entry {
    let summary = tail::describe(&session.path);
    let haystack = format!("{} {}", summary.project, summary.label).to_lowercase();
    Entry {
        age: age(session.modified),
        path: session.path,
        project: summary.project,
        label: summary.label,
        haystack,
    }
}

fn age(modified: SystemTime) -> String {
    let secs = modified.elapsed().map(|d| d.as_secs()).unwrap_or(0);
    match secs {
        0..=59 => "now".to_string(),
        60..=3599 => format!("{}m", secs / 60),
        3600..=86_399 => format!("{}h", secs / 3600),
        _ => format!("{}d", secs / 86_400),
    }
}

// Cuts to a display width with an ellipsis; wide characters count as two columns.
fn fit(text: &str, width: usize) -> String {
    let total: usize = text.chars().map(|c| c.width().unwrap_or(0)).sum();
    if total <= width {
        return text.to_string();
    }
    let mut out = String::new();
    let mut used = 0;
    for c in text.chars() {
        let w = c.width().unwrap_or(0);
        if used + w + 1 > width {
            break;
        }
        out.push(c);
        used += w;
    }
    out.push('…');
    out
}

pub fn contains(rect: Rect, col: u16, row: u16) -> bool {
    col >= rect.x && col < rect.x + rect.width && row >= rect.y && row < rect.y + rect.height
}

pub fn centered(area: Rect, max_width: u16, max_height: u16) -> Rect {
    let width = area.width.saturating_sub(4).min(max_width);
    let height = area.height.saturating_sub(2).min(max_height);
    Rect {
        x: area.x + (area.width - width) / 2,
        y: area.y + (area.height - height) / 2,
        width,
        height,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picker(labels: &[&str]) -> Picker {
        let entries = labels
            .iter()
            .map(|l| Entry {
                path: PathBuf::from(l),
                project: "shop".into(),
                label: l.to_string(),
                age: "1m".into(),
                haystack: format!("shop {}", l.to_lowercase()),
            })
            .collect();
        Picker {
            entries,
            query: String::new(),
            selected: 0,
            state: ListState::default(),
            current: PathBuf::new(),
            popup: Rect::default(),
            list_area: Rect::default(),
        }
    }

    fn press(p: &mut Picker, code: KeyCode) -> Outcome {
        p.key(KeyEvent::new(code, KeyModifiers::NONE))
    }

    #[test]
    fn every_typed_word_must_match_and_enter_opens_the_selection() {
        let mut p = picker(&["Fix cart bug", "Add login", "Fix login redirect"]);
        for c in "fix login".chars() {
            press(&mut p, KeyCode::Char(c));
        }
        assert_eq!(p.visible().len(), 1);
        assert!(
            matches!(press(&mut p, KeyCode::Enter), Outcome::Open(path) if path == Path::new("Fix login redirect"))
        );
        assert!(matches!(press(&mut p, KeyCode::Esc), Outcome::Close));
    }

    #[test]
    fn selection_stays_inside_the_filtered_list() {
        let mut p = picker(&["a", "b"]);
        for _ in 0..5 {
            press(&mut p, KeyCode::Down);
        }
        assert_eq!(p.selected, 1);
        press(&mut p, KeyCode::Char('z'));
        assert_eq!(p.selected, 0);
        assert!(matches!(press(&mut p, KeyCode::Enter), Outcome::Stay));
    }

    #[test]
    fn long_labels_are_cut_to_width() {
        assert_eq!(fit("short", 10), "short");
        assert_eq!(fit("abcdefghij", 6), "abcde…");
    }
}
