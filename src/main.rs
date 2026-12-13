mod highlight;
mod icons;
mod mask;
mod parse;
mod tail;
mod theme;
mod ui;

use color_eyre::eyre::eyre;
use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use highlight::Highlighter;
use icons::Icons;
use parse::{Call, Calls, Status};
use ratatui::{
    DefaultTerminal, Frame,
    layout::{Constraint, Layout, Margin, Rect},
    style::{Modifier, Style, Stylize},
    text::Text,
    widgets::{Block, List, ListItem, ListState, Paragraph, Wrap},
};
use std::{path::PathBuf, time::Duration};
use tail::{LiveOutput, Tailer};
use theme::Theme;
use ui::{Look, detail_text, row, view_text};

const SCROLL_STEP: u16 = 10;
// Only the end of a background log matters; this bounds the per-frame read.
const LIVE_TAIL_BYTES: u64 = 64 * 1024;

const USAGE: &str = "usage: skopos [--plain] [--theme NAME|FILE] [SESSION.jsonl]

  --plain        standard Unicode icons instead of Nerd Font glyphs (or SKOPOS_ICONS=plain)
  --theme X      default, gruvbox, or a TOML file (or SKOPOS_THEME); with neither, ~/.config/skopos/theme.toml is used if present

With no session file, the newest transcript in ~/.claude/projects is followed.";

struct Options {
    path: Option<PathBuf>,
    plain: bool,
    theme: Option<String>,
}

fn parse_args(args: impl IntoIterator<Item = String>) -> Result<Option<Options>, String> {
    let mut options = Options {
        path: None,
        plain: std::env::var("SKOPOS_ICONS").is_ok_and(|v| v == "plain"),
        theme: std::env::var("SKOPOS_THEME").ok().filter(|v| !v.is_empty()),
    };
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => return Ok(None),
            "--plain" => options.plain = true,
            "--theme" => {
                options.theme = Some(args.next().ok_or("--theme needs a value")?);
            }
            flag if flag.starts_with('-') => return Err(format!("unknown option {flag}")),
            _ => options.path = Some(PathBuf::from(arg)),
        }
    }
    Ok(Some(options))
}

fn main() -> color_eyre::Result<()> {
    color_eyre::install()?;
    let options = match parse_args(std::env::args().skip(1)) {
        Ok(Some(options)) => options,
        Ok(None) => {
            println!("{USAGE}");
            return Ok(());
        }
        Err(message) => return Err(eyre!("{message}\n\n{USAGE}")),
    };
    let theme = Theme::load(options.theme.as_deref()).map_err(|e| eyre!(e))?;
    let icons = if options.plain {
        Icons::plain()
    } else {
        Icons::nerd()
    };
    let path = options
        .path
        .or_else(tail::newest_session)
        .ok_or_else(|| eyre!("no session file found in ~/.claude/projects"))?;
    let terminal = ratatui::init();
    let result = App::new(path, Look { icons, theme }).run(terminal);
    ratatui::restore();
    result
}

type Cache = Option<((usize, usize), Text<'static>)>;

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
    look: Look,
    // Highlighting is slow, so a finished call's rendered text is kept until the selection or its output changes.
    cache: Cache,
    // The Enter view: one call full-screen with metadata, scrolled on its own.
    view_open: bool,
    view_scroll: u16,
    view_cache: Cache,
    follow: bool,
    running: bool,
}

impl App {
    fn new(path: PathBuf, look: Look) -> Self {
        Self {
            tailer: Tailer::new(path.clone()),
            path,
            calls: Calls::default(),
            state: ListState::default(),
            scroll: 0,
            shown: None,
            pin: true,
            hl: Highlighter::new(&look.theme),
            look,
            cache: None,
            view_open: false,
            view_scroll: 0,
            view_cache: None,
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
        let theme = &self.look.theme;
        if let Some(bg) = theme.bg {
            let paint = Style::new().bg(bg.color()).fg(theme.fg.color());
            frame.render_widget(Block::new().style(paint), frame.area());
        }
        let [main, footer] =
            Layout::vertical([Constraint::Min(0), Constraint::Length(1)]).areas(frame.area());
        if self.view_open {
            self.render_view(frame, main);
        } else {
            self.render_panes(frame, main);
        }
        self.render_footer(frame, footer);
    }

    fn framed(&self, title: String) -> Block<'static> {
        Block::bordered()
            .border_style(Style::new().fg(self.look.theme.dim.color()))
            .title(title.bold())
    }

    fn render_panes(&mut self, frame: &mut Frame, main: Rect) {
        let [left, right] =
            Layout::horizontal([Constraint::Percentage(40), Constraint::Percentage(60)])
                .areas(main);

        let items: Vec<ListItem> = self.calls.list.iter().map(|c| row(c, &self.look)).collect();
        let title = format!(
            " {} ",
            self.calls.meta.title.as_deref().unwrap_or("commands")
        );
        let list = List::new(items).block(self.framed(title)).highlight_style(
            Style::new()
                .bg(self.look.theme.selection.color())
                .add_modifier(Modifier::BOLD),
        );
        frame.render_stateful_widget(list, left, &mut self.state);

        // A new selection starts at the top of its output.
        let selected = self.state.selected();
        if selected != self.shown {
            self.shown = selected;
            self.scroll = 0;
            self.pin = true;
        }
        let call = selected.and_then(|i| self.calls.list.get(i));
        let live = call.and_then(live_output);
        let is_live = live.is_some();
        let detail = match call {
            Some(call) => {
                // Running and live calls change every frame, so only finished ones are cached.
                let cacheable = live.is_none() && call.status != Status::Running;
                let key = (selected.unwrap_or(0), call.output.len());
                cached(&mut self.cache, key, cacheable, || {
                    detail_text(call, live, &self.hl, &self.look)
                })
            }
            None => Text::from("no calls yet").dim(),
        };
        let max_scroll = wrapped_overflow(&detail, right);
        self.scroll = if is_live && self.pin {
            max_scroll
        } else {
            self.scroll.min(max_scroll)
        };
        frame.render_widget(
            Paragraph::new(detail)
                .wrap(Wrap { trim: false })
                .block(self.framed(" skopos · output ".into()))
                .scroll((self.scroll, 0)),
            right,
        );
    }

    fn render_view(&mut self, frame: &mut Frame, area: Rect) {
        let Some(index) = self.state.selected() else {
            self.view_open = false;
            return;
        };
        let Some(call) = self.calls.list.get(index) else {
            self.view_open = false;
            return;
        };
        let live = live_output(call);
        let cacheable = live.is_none() && call.status != Status::Running;
        let key = (index, call.output.len());
        let text = cached(&mut self.view_cache, key, cacheable, || {
            view_text(call, live, &self.hl, &self.look)
        });
        self.view_scroll = self.view_scroll.min(wrapped_overflow(&text, area));
        let title = format!(
            " {}{} · details ",
            self.look.icons.tool(&call.name),
            call.name
        );
        frame.render_widget(
            Paragraph::new(text)
                .wrap(Wrap { trim: false })
                .block(self.framed(title))
                .scroll((self.view_scroll, 0)),
            area,
        );
    }

    fn render_footer(&self, frame: &mut Frame, footer: Rect) {
        let name = self
            .path
            .file_name()
            .map(|n| n.to_string_lossy())
            .unwrap_or_default();
        let icons = &self.look.icons;
        let context = [
            Some(name.to_string()),
            self.calls
                .meta
                .branch
                .as_ref()
                .map(|b| format!("{}{b}", icons.branch)),
            self.calls
                .meta
                .model
                .as_ref()
                .map(|m| format!("{}{m}", icons.model)),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ");
        let hints = if self.view_open {
            "esc back · j/k scroll · J/K page · g/G top/bottom".to_string()
        } else {
            let follow = if self.follow { "follow" } else { "paused" };
            format!(
                "{} rows · {follow} · j/k move · enter details · f follow · q quit",
                self.calls.list.len()
            )
        };
        frame.render_widget(Paragraph::new(format!("{context} · {hints}")).dim(), footer);
    }

    fn on_key(&mut self, key: KeyEvent) {
        if key.modifiers == KeyModifiers::CONTROL && key.code == KeyCode::Char('c') {
            self.running = false;
        } else if self.view_open {
            self.on_view_key(key.code);
        } else {
            self.on_list_key(key.code);
        }
    }

    fn on_view_key(&mut self, code: KeyCode) {
        match code {
            KeyCode::Esc | KeyCode::Char('q') | KeyCode::Enter | KeyCode::Backspace => {
                self.view_open = false
            }
            KeyCode::Char('j') | KeyCode::Down => {
                self.view_scroll = self.view_scroll.saturating_add(1)
            }
            KeyCode::Char('k') | KeyCode::Up => {
                self.view_scroll = self.view_scroll.saturating_sub(1)
            }
            KeyCode::Char('J') | KeyCode::PageDown => {
                self.view_scroll = self.view_scroll.saturating_add(SCROLL_STEP)
            }
            KeyCode::Char('K') | KeyCode::PageUp => {
                self.view_scroll = self.view_scroll.saturating_sub(SCROLL_STEP)
            }
            KeyCode::Char('g') => self.view_scroll = 0,
            // Clamped to the real end at render time.
            KeyCode::Char('G') => self.view_scroll = u16::MAX,
            _ => {}
        }
    }

    fn on_list_key(&mut self, code: KeyCode) {
        let last = self.calls.list.len().saturating_sub(1);
        let current = self.state.selected().unwrap_or(0);
        match code {
            KeyCode::Esc | KeyCode::Char('q') => self.running = false,
            KeyCode::Char('j') | KeyCode::Down => {
                self.follow = false;
                self.state.select(Some((current + 1).min(last)));
            }
            KeyCode::Char('k') | KeyCode::Up => {
                self.follow = false;
                self.state.select(Some(current.saturating_sub(1)));
            }
            KeyCode::Char('g') => {
                self.follow = false;
                self.state.select(Some(0));
            }
            KeyCode::Char('G') => self.follow = true,
            KeyCode::Char('f') => self.follow = !self.follow,
            KeyCode::Char('J') | KeyCode::PageDown => {
                self.scroll = self.scroll.saturating_add(SCROLL_STEP)
            }
            KeyCode::Char('K') | KeyCode::PageUp => {
                self.pin = false;
                self.scroll = self.scroll.saturating_sub(SCROLL_STEP)
            }
            KeyCode::Enter if self.state.selected().is_some() => {
                // New rows must not swap the call out from under an open view.
                self.follow = false;
                self.view_scroll = 0;
                self.view_open = true;
            }
            _ => {}
        }
    }
}

fn live_output(call: &Call) -> Option<LiveOutput> {
    call.live_path.as_ref().map(|path| {
        tail::read_tail(path, LIVE_TAIL_BYTES).unwrap_or(LiveOutput {
            text: "(output file not readable)".into(),
            age: None,
        })
    })
}

fn cached(
    cache: &mut Cache,
    key: (usize, usize),
    cacheable: bool,
    build: impl FnOnce() -> Text<'static>,
) -> Text<'static> {
    if cacheable
        && let Some((cached_key, text)) = cache
        && *cached_key == key
    {
        return text.clone();
    }
    let text = build();
    if cacheable {
        *cache = Some((key, text.clone()));
    }
    text
}

// Wrapped lines beyond the visible height, so scrolling can stop at the real end.
fn wrapped_overflow(text: &Text<'static>, area: Rect) -> u16 {
    let inner = area.inner(Margin::new(1, 1));
    let lines = Paragraph::new(text.clone())
        .wrap(Wrap { trim: false })
        .line_count(inner.width);
    lines
        .saturating_sub(inner.height as usize)
        .min(u16::MAX as usize) as u16
}
