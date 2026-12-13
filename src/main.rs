mod highlight;
mod mask;
mod parse;
mod tail;

use color_eyre::eyre::eyre;
use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use highlight::Highlighter;
use mask::scrub;
use parse::{Calls, Status};
use ratatui::{
    DefaultTerminal, Frame,
    layout::{Constraint, Layout, Margin},
    style::{Color, Modifier, Style, Stylize},
    text::{Line, Span, Text},
    widgets::{Block, List, ListItem, ListState, Paragraph, Wrap},
};
use std::{path::PathBuf, time::Duration};
use tail::{LiveOutput, Tailer};

// Output is capped so one huge result cannot stall rendering.
const MAX_OUTPUT_LINES: usize = 2000;
const SCROLL_STEP: u16 = 10;
// Only the end of a background log matters; this bounds the per-frame read.
const LIVE_TAIL_BYTES: u64 = 64 * 1024;

fn main() -> color_eyre::Result<()> {
    color_eyre::install()?;
    let path = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .or_else(tail::newest_session)
        .ok_or_else(|| eyre!("no session file found in ~/.claude/projects"))?;
    let terminal = ratatui::init();
    let result = App::new(path).run(terminal);
    ratatui::restore();
    result
}

struct App {
    path: PathBuf,
    tailer: Tailer,
    calls: Calls,
    state: ListState,
    scroll: u16,
    shown: Option<usize>,
    // A live (background) call sticks to the bottom until the user scrolls up.
    pin: bool,
    hl: Highlighter,
    // Highlighting is slow, so a finished call's rendered detail is kept until the selection or its output changes.
    cache: Option<((usize, usize), Text<'static>)>,
    follow: bool,
    running: bool,
}

impl App {
    fn new(path: PathBuf) -> Self {
        Self {
            tailer: Tailer::new(path.clone()),
            path,
            calls: Calls::default(),
            state: ListState::default(),
            scroll: 0,
            shown: None,
            pin: true,
            hl: Highlighter::new(),
            cache: None,
            follow: true,
            running: true,
        }
    }

    fn run(mut self, mut terminal: DefaultTerminal) -> color_eyre::Result<()> {
        while self.running {
            // A read error (file rotated or briefly missing) just skips this tick.
            if let Ok(lines) = self.tailer.poll() {
                for line in lines {
                    self.calls.feed(&line);
                }
            }
            if self.follow && !self.calls.list.is_empty() {
                self.state.select(Some(self.calls.list.len() - 1));
            }
            terminal.draw(|frame| self.render(frame))?;
            if event::poll(Duration::from_millis(250))?
                && let Event::Key(key) = event::read()?
                // Press only; release events would double every keystroke.
                && key.kind == KeyEventKind::Press
            {
                self.on_key(key);
            }
        }
        Ok(())
    }

    fn render(&mut self, frame: &mut Frame) {
        let [main, footer] =
            Layout::vertical([Constraint::Min(0), Constraint::Length(1)]).areas(frame.area());
        let [left, right] =
            Layout::horizontal([Constraint::Percentage(40), Constraint::Percentage(60)])
                .areas(main);

        let items: Vec<ListItem> = self
            .calls
            .list
            .iter()
            .map(|call| {
                let (icon, color) = status_style(call.status);
                // Fixed-width marker and time keep names aligned; the summary is last because it gets clipped.
                let marker = if call.sidechain { "↳" } else { " " };
                // Background commands return instantly, so a check mark would lie about them.
                let (icon, color) = if call.live_path.is_some() {
                    ("⟳", Color::Cyan)
                } else {
                    (icon, color)
                };
                ListItem::new(Line::from(vec![
                    Span::styled(format!("{icon}{marker}"), Style::new().fg(color)),
                    Span::styled(format!("{:>7} ", call.elapsed_label()), Style::new().dim()),
                    Span::styled(call.name.clone(), Style::new().add_modifier(Modifier::BOLD)),
                    Span::raw(format!("  {}", call.summary)),
                ]))
            })
            .collect();
        let list = List::new(items)
            .block(Block::bordered().title(" commands ".bold()))
            .highlight_style(Style::new().add_modifier(Modifier::REVERSED));
        frame.render_stateful_widget(list, left, &mut self.state);

        // A new selection starts at the top of its output.
        let selected = self.state.selected();
        if selected != self.shown {
            self.shown = selected;
            self.scroll = 0;
            self.pin = true;
        }
        let call = selected.and_then(|i| self.calls.list.get(i));
        let live = call.and_then(|c| c.live_path.as_ref()).map(|path| {
            tail::read_tail(path, LIVE_TAIL_BYTES).unwrap_or(LiveOutput {
                text: "(output file not readable)".into(),
                age: None,
            })
        });
        let is_live = live.is_some();
        let detail = match call {
            Some(call) => {
                // Running and live calls change every frame, so only finished ones are cached.
                let cacheable = live.is_none() && call.status != Status::Running;
                let key = (selected.unwrap_or(0), call.output.len());
                let hit = match &self.cache {
                    Some((cached_key, text)) if cacheable && *cached_key == key => {
                        Some(text.clone())
                    }
                    _ => None,
                };
                match hit {
                    Some(text) => text,
                    None => {
                        let text = detail_text(call, live, &self.hl);
                        if cacheable {
                            self.cache = Some((key, text.clone()));
                        }
                        text
                    }
                }
            }
            None => Text::from("no calls yet").dim(),
        };
        // Clamp against the wrapped height so J cannot scroll into blank space.
        let body = Paragraph::new(detail).wrap(Wrap { trim: false });
        let inner = right.inner(Margin::new(1, 1));
        let max_scroll = body
            .line_count(inner.width)
            .saturating_sub(inner.height as usize);
        let max_scroll = max_scroll.min(u16::MAX as usize) as u16;
        self.scroll = if is_live && self.pin {
            max_scroll
        } else {
            self.scroll.min(max_scroll)
        };
        frame.render_widget(
            body.block(Block::bordered().title(" skopos · output ".bold()))
                .scroll((self.scroll, 0)),
            right,
        );

        let name = self
            .path
            .file_name()
            .map(|n| n.to_string_lossy())
            .unwrap_or_default();
        let follow = if self.follow { "follow" } else { "paused" };
        frame.render_widget(
            Paragraph::new(format!(
                "{name} · {} calls · {follow} · j/k select · J/K scroll output · f follow · g/G top/bottom · q quit",
                self.calls.list.len()
            ))
            .dim(),
            footer,
        );
    }

    fn on_key(&mut self, key: KeyEvent) {
        let last = self.calls.list.len().saturating_sub(1);
        let current = self.state.selected().unwrap_or(0);
        match (key.modifiers, key.code) {
            (_, KeyCode::Esc | KeyCode::Char('q'))
            | (KeyModifiers::CONTROL, KeyCode::Char('c')) => self.running = false,
            (_, KeyCode::Char('j') | KeyCode::Down) => {
                self.follow = false;
                self.state.select(Some((current + 1).min(last)));
            }
            (_, KeyCode::Char('k') | KeyCode::Up) => {
                self.follow = false;
                self.state.select(Some(current.saturating_sub(1)));
            }
            (_, KeyCode::Char('g')) => {
                self.follow = false;
                self.state.select(Some(0));
            }
            (_, KeyCode::Char('G')) => self.follow = true,
            (_, KeyCode::Char('f')) => self.follow = !self.follow,
            (_, KeyCode::Char('J') | KeyCode::PageDown) => {
                self.scroll = self.scroll.saturating_add(SCROLL_STEP)
            }
            (_, KeyCode::Char('K') | KeyCode::PageUp) => {
                self.pin = false;
                self.scroll = self.scroll.saturating_sub(SCROLL_STEP)
            }
            _ => {}
        }
    }
}

fn status_style(status: Status) -> (&'static str, Color) {
    match status {
        Status::Running => ("…", Color::Yellow),
        Status::Ok => ("✓", Color::Green),
        Status::Error => ("✗", Color::Red),
    }
}

fn detail_text(call: &parse::Call, live: Option<LiveOutput>, hl: &Highlighter) -> Text<'static> {
    let (icon, color) = status_style(call.status);
    let mut lines = vec![
        Line::from(vec![
            Span::styled(format!("{icon} "), Style::new().fg(color)),
            Span::styled(call.name.clone(), Style::new().add_modifier(Modifier::BOLD)),
            Span::raw(format!("  {}", call.elapsed_label())).dim(),
            Span::raw(if call.sidechain { "  ↳ subagent" } else { "" }).dim(),
            Span::raw(if live.is_some() {
                "  ⟳ background"
            } else {
                ""
            })
            .cyan(),
        ]),
        Line::raw(""),
    ];
    lines.extend(input_lines(call, hl));
    lines.push(Line::raw(""));
    if call.status == Status::Running {
        lines.push(Line::from("running… output arrives when the command exits").dim());
    }
    match live {
        Some(live) => {
            let age = live
                .age
                .map(|a| format!("updated {}s ago", a.as_secs()))
                .unwrap_or_default();
            lines.push(Line::from(format!("── live output · {age} ──")).dim());
            // A live log is plain text and shows its newest lines.
            let output = scrub(&live.text);
            let hidden = output.lines().count().saturating_sub(MAX_OUTPUT_LINES);
            lines.extend(
                output
                    .lines()
                    .skip(hidden)
                    .map(|l| Line::raw(l.to_string())),
            );
        }
        None => lines.extend(output_lines(call, hl)),
    }
    Text::from(lines)
}

fn input_lines(call: &parse::Call, hl: &Highlighter) -> Vec<Line<'static>> {
    let is_bash = call.name == "Bash";
    let Some(syntax) = hl.by_extension(if is_bash { "sh" } else { "json" }) else {
        return call
            .input
            .lines()
            .map(|l| Line::from(format!("$ {l}")).cyan())
            .collect();
    };
    let mut lines = hl.lines(&call.input, syntax);
    if is_bash {
        for (i, line) in lines.iter_mut().enumerate() {
            let prompt = if i == 0 { "$ " } else { "  " };
            line.spans
                .insert(0, Span::styled(prompt, Style::new().cyan()));
        }
    }
    lines
}

fn output_lines(call: &parse::Call, hl: &Highlighter) -> Vec<Line<'static>> {
    let total = call.output.lines().count();
    let shown = call
        .output
        .lines()
        .take(MAX_OUTPUT_LINES)
        .collect::<Vec<_>>()
        .join("\n");
    let mut lines = highlighted_output(call, &shown, hl);
    if total > MAX_OUTPUT_LINES {
        lines.push(Line::from(format!("… {} more lines", total - MAX_OUTPUT_LINES)).dim());
    }
    lines
}

fn highlighted_output(call: &parse::Call, text: &str, hl: &Highlighter) -> Vec<Line<'static>> {
    let plain = || text.lines().map(|l| Line::raw(l.to_string())).collect();
    if call.name == "Read" {
        let Some(syntax) = call.ext.as_deref().and_then(|e| hl.by_extension(e)) else {
            return plain();
        };
        // Read prefixes every line with its number; highlight the code alone and keep the numbers dim.
        let (gutters, code): (Vec<&str>, Vec<&str>) = text.lines().map(split_gutter).unzip();
        let mut lines = hl.lines(&(code.join("\n") + "\n"), syntax);
        for (line, gutter) in lines.iter_mut().zip(gutters) {
            line.spans.insert(0, Span::raw(gutter.to_string()).dim());
        }
        return lines;
    }
    match hl.detect(text) {
        Some(syntax) => hl.lines(text, syntax),
        None => plain(),
    }
}

// "  12 code" -> ("  12 ", "code"). Tabs were already turned into spaces by scrub.
fn split_gutter(line: &str) -> (&str, &str) {
    let trimmed = line.trim_start();
    let digits = trimmed.chars().take_while(char::is_ascii_digit).count();
    if digits > 0 && trimmed[digits..].starts_with(' ') {
        line.split_at(line.len() - trimmed.len() + digits + 1)
    } else {
        ("", line)
    }
}

#[cfg(test)]
mod tests {
    use super::split_gutter;

    #[test]
    fn splits_read_gutter() {
        assert_eq!(
            split_gutter("  155         return 1;"),
            ("  155 ", "        return 1;")
        );
        assert_eq!(split_gutter("no gutter"), ("", "no gutter"));
        assert_eq!(split_gutter("2026 was a year"), ("2026 ", "was a year"));
    }
}
