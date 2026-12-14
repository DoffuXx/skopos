use crate::{
    parse::{Call, Kind, Status},
    picker::contains,
    shape,
    style::{self, Tone, centered},
    ui::Look,
};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{
    Frame,
    layout::Rect,
    style::Style,
    text::{Line, Span},
    widgets::{List, ListItem, ListState},
};

const PAGE: usize = 10;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Reason {
    Failed,
    Blocked,
    Interrupted,
}

pub struct Problem {
    // Index into the call list, so Enter can select the row.
    pub row: usize,
    pub reason: Reason,
    tool: String,
    summary: String,
    detail: String,
}

pub enum Outcome {
    Stay,
    Close,
    Go(usize),
}

// What counts as a problem: a failed call, one the permission classifier blocked, or one cut short.
pub fn reason(call: &Call) -> Option<Reason> {
    if call.kind != Kind::Tool {
        return None;
    }
    if call.decision.as_ref().is_some_and(|d| !d.accepted) {
        Some(Reason::Blocked)
    } else if call.status == Status::Error {
        Some(Reason::Failed)
    } else if call.interrupted {
        Some(Reason::Interrupted)
    } else {
        None
    }
}

pub fn count(calls: &[Call]) -> usize {
    calls.iter().filter(|c| reason(c).is_some()).count()
}

// The next (or previous) problem row after `from`, wrapping around; None when there is none.
pub fn step(calls: &[Call], from: usize, forward: bool) -> Option<usize> {
    let rows: Vec<usize> = calls
        .iter()
        .enumerate()
        .filter(|(_, c)| reason(c).is_some())
        .map(|(i, _)| i)
        .collect();
    if forward {
        rows.iter()
            .copied()
            .find(|&r| r > from)
            .or(rows.first().copied())
    } else {
        rows.iter()
            .copied()
            .rev()
            .find(|&r| r < from)
            .or(rows.last().copied())
    }
}

// The line that says why: the first error-looking line of the output, else its first line.
fn detail(call: &Call) -> String {
    let lines = call
        .output
        .lines()
        .chain(call.stderr.lines())
        .map(str::trim)
        .filter(|l| !l.is_empty());
    let all: Vec<&str> = lines.collect();
    all.iter()
        .find(|l| shape::is_error(l))
        .or(all.first())
        .map(|l| l.to_string())
        .unwrap_or_default()
}

pub struct Problems {
    popup: Rect,
    list_area: Rect,
    items: Vec<Problem>,
    selected: usize,
    state: ListState,
}

impl Problems {
    pub fn open(calls: &[Call], current: Option<usize>) -> Self {
        let items: Vec<Problem> = calls
            .iter()
            .enumerate()
            .filter_map(|(row, call)| {
                Some(Problem {
                    row,
                    reason: reason(call)?,
                    tool: call.display_name().to_string(),
                    summary: call.summary.clone(),
                    detail: detail(call),
                })
            })
            .collect();
        // Start on the first problem at or after the selected row, so opening it from a row moves forward.
        let selected = current
            .and_then(|c| items.iter().position(|p| p.row >= c))
            .unwrap_or(0);
        Self {
            popup: Rect::default(),
            list_area: Rect::default(),
            items,
            selected,
            state: ListState::default(),
        }
    }

    pub fn key(&mut self, key: KeyEvent) -> Outcome {
        let last = self.items.len().saturating_sub(1);
        match key.code {
            KeyCode::Esc | KeyCode::Char('q' | '!') => return Outcome::Close,
            KeyCode::Enter => {
                if let Some(problem) = self.items.get(self.selected) {
                    return Outcome::Go(problem.row);
                }
            }
            KeyCode::Down | KeyCode::Char('j') => self.selected = (self.selected + 1).min(last),
            KeyCode::Up | KeyCode::Char('k') => self.selected = self.selected.saturating_sub(1),
            KeyCode::PageDown => self.selected = (self.selected + PAGE).min(last),
            KeyCode::PageUp => self.selected = self.selected.saturating_sub(PAGE),
            KeyCode::Char('g') | KeyCode::Home => self.selected = 0,
            KeyCode::Char('G') | KeyCode::End => self.selected = last,
            _ => {}
        }
        Outcome::Stay
    }

    pub fn click(&mut self, col: u16, row: u16) -> Outcome {
        if !contains(self.popup, col, row) {
            return Outcome::Close;
        }
        if contains(self.list_area, col, row) {
            let index = self.state.offset() + usize::from(row - self.list_area.y);
            if index < self.items.len() {
                self.selected = index;
                return self.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
            }
        }
        Outcome::Stay
    }

    pub fn scroll(&mut self, delta: isize) {
        let last = self.items.len().saturating_sub(1);
        self.selected = self.selected.saturating_add_signed(delta).min(last);
    }

    pub fn draw(&mut self, frame: &mut Frame, area: Rect, look: &Look) {
        let (t, icons) = (&look.theme, &look.icons);
        // Sized to what it lists, so one problem does not sit in a mostly empty box.
        let popup = centered(area, 120, (self.items.len() as u16 + 4).clamp(6, 24));
        self.popup = popup;
        style::clear(frame, t, popup);
        let block = style::popup(
            t,
            format!(" problems · {} ", self.items.len()),
            Tone::Error,
            "↑/↓ move · enter go to the call · esc close",
        );
        let inner = block.inner(popup);
        frame.render_widget(block, popup);
        if self.items.is_empty() {
            frame.render_widget(
                ratatui::widgets::Paragraph::new("no failed, blocked or interrupted calls")
                    .style(style::tone(t, Tone::Ok)),
                inner,
            );
            return;
        }
        let width = usize::from(inner.width);
        let rows: Vec<ListItem> = self
            .items
            .iter()
            .map(|p| {
                let (icon, label, color) = match p.reason {
                    Reason::Failed => (icons.error, "failed", t.red),
                    Reason::Blocked => (icons.blocked, "blocked", t.orange),
                    Reason::Interrupted => (icons.interrupted, "interrupted", t.yellow),
                };
                let head = format!("{icon} {label:<11} {}  {}", p.tool, p.summary);
                let room = width.saturating_sub(head.chars().count() + 4);
                let mut spans = vec![Span::styled(
                    shape::truncate_cell_to(&head, width.saturating_sub(2)),
                    Style::new().fg(color.color()),
                )];
                if room > 8 && !p.detail.is_empty() {
                    spans.push(Span::styled(
                        format!("  {}", shape::truncate_cell_to(&p.detail, room)),
                        style::muted(),
                    ));
                }
                ListItem::new(Line::from(spans))
            })
            .collect();
        self.selected = self.selected.min(rows.len() - 1);
        self.state.select(Some(self.selected));
        let list = List::new(rows).highlight_style(style::selected(t));
        self.list_area = inner;
        frame.render_stateful_widget(list, inner, &mut self.state);
        style::round_selection(
            frame,
            look,
            inner,
            self.selected.saturating_sub(self.state.offset()),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::Calls;

    fn calls() -> Vec<Call> {
        let mut calls = Calls::default();
        let line = |id: &str, result: &str| {
            format!(
                r#"{{"type":"assistant","message":{{"content":[{{"type":"tool_use","id":"{id}","name":"Bash","input":{{"command":"run {id}"}}}}]}}}}"#
            ) + "\n"
                + result
        };
        let ok = |id: &str| {
            format!(
                r#"{{"type":"user","message":{{"content":[{{"type":"tool_result","tool_use_id":"{id}","content":"fine"}}]}}}}"#
            )
        };
        let bad = |id: &str| {
            format!(
                r#"{{"type":"user","message":{{"content":[{{"type":"tool_result","tool_use_id":"{id}","is_error":true,"content":"first\nsrc/a.ts: error TS2322: bad type"}}]}}}}"#
            )
        };
        for (id, result) in [
            ("a", ok("a")),
            ("b", bad("b")),
            ("c", ok("c")),
            ("d", bad("d")),
        ] {
            for l in line(id, &result).lines() {
                calls.feed(l);
            }
        }
        calls.list
    }

    #[test]
    fn failed_calls_are_found_and_the_reason_line_is_the_error_one() {
        let calls = calls();
        assert_eq!(count(&calls), 2);
        assert_eq!(reason(&calls[1]), Some(Reason::Failed));
        assert_eq!(reason(&calls[0]), None);
        assert_eq!(detail(&calls[1]), "src/a.ts: error TS2322: bad type");
    }

    #[test]
    fn stepping_wraps_in_both_directions() {
        let calls = calls();
        assert_eq!(step(&calls, 0, true), Some(1));
        assert_eq!(step(&calls, 1, true), Some(3));
        assert_eq!(step(&calls, 3, true), Some(1));
        assert_eq!(step(&calls, 3, false), Some(1));
        assert_eq!(step(&calls, 1, false), Some(3));
        assert_eq!(step(&calls[..1], 0, true), None);
    }

    #[test]
    fn opening_from_a_row_starts_on_the_next_problem_and_enter_goes_to_it() {
        let calls = calls();
        let mut problems = Problems::open(&calls, Some(2));
        let enter = KeyEvent::new(KeyCode::Enter, crossterm::event::KeyModifiers::NONE);
        assert!(matches!(problems.key(enter), Outcome::Go(3)));
        let esc = KeyEvent::new(KeyCode::Esc, crossterm::event::KeyModifiers::NONE);
        assert!(matches!(problems.key(esc), Outcome::Close));
    }
}
