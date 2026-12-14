mod ask;
mod flow;
mod highlight;
mod icons;
mod mask;
mod md;
mod parse;
mod picker;
mod pipeline;
mod problems;
mod rows;
mod settings;
mod shape;
mod tail;
mod theme;
mod ui;

use ask::{Ask, Reply};
use color_eyre::eyre::eyre;
use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use highlight::Highlighter;
use icons::Icons;
use parse::{Call, Calls, Status};
use picker::{Outcome, Picker};
use problems::Problems;
use ratatui::{
    DefaultTerminal, Frame,
    layout::{Constraint, Direction, Layout, Margin, Rect},
    style::{Modifier, Style, Stylize},
    text::Text,
    widgets::{Block, List, ListItem, ListState, Paragraph},
};
use settings::{MAX_SPLIT, MIN_SPLIT, Settings};
use std::{
    collections::HashMap,
    io::Write,
    path::PathBuf,
    sync::mpsc::{self, Receiver, Sender},
    time::{Duration, Instant},
};
use tail::{LiveOutput, Tailer};
use theme::Theme;
use ui::{Look, ask_lines, detail_text, row, view_text};

const SCROLL_STEP: u16 = 10;
// Past this a line of text is too long to scan; the details view stops stretching on a wide terminal.
const VIEW_MAX_WIDTH: u16 = 140;
const TOAST_SECS: u64 = 3;
// Terminals cap how much a clipboard escape may carry (often ~100 KB).
const COPY_MAX_BYTES: usize = 90_000;
// Only the end of a background log matters; this bounds the per-frame read.
const LIVE_TAIL_BYTES: u64 = 64 * 1024;

const USAGE: &str = "usage: skopos [--plain] [--theme NAME|FILE] [SESSION.jsonl]

  --plain        standard Unicode icons instead of Nerd Font glyphs (or SKOPOS_ICONS=plain)
  --theme X      a built-in (default, gruvbox, nord, dracula, tokyo-night, catppuccin, solarized-dark,
                 solarized-light, one-dark) or a TOML file (or SKOPOS_THEME); with neither,
                 ~/.config/skopos/theme.toml is used if present. Press t to cycle the built-ins.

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
    let settings = Settings::load();
    // --theme and SKOPOS_THEME win, then the user's theme.toml, then what `t` last picked.
    let remembered = settings
        .theme
        .clone()
        .filter(|_| !theme::has_config_theme());
    let choice = options.theme.clone().or(remembered);
    let theme = Theme::load(choice.as_deref()).map_err(|e| eyre!(e))?;
    let icons = if options.plain {
        Icons::plain()
    } else {
        Icons::nerd()
    };
    let path = options
        .path
        .or_else(tail::newest_session)
        .ok_or_else(|| eyre!("no session file found in ~/.claude/projects"))?;
    // `t` continues from the theme in use, whether it was named, defaulted, or a file that matches a built-in.
    let theme_index = Theme::NAMES
        .iter()
        .position(|name| Theme::builtin(name).as_ref() == Some(&theme));
    let terminal = ratatui::init();
    let look = Look {
        icons,
        theme,
        flow: settings.flow.unwrap_or(true),
    };
    let result = App::new(path, &settings, look, theme_index).run(terminal);
    ratatui::restore();
    result
}

// Keyed by (row, output length, pane width): tables re-flow when the pane resizes.
type Cache = Option<((usize, usize, u16), Text<'static>)>;

// Where the next search or error jump goes, resolved at render time when the rows are known.
#[derive(Clone, Copy)]
enum Jump {
    Search { forward: bool },
    Error { forward: bool },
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
    look: Look,
    // Highlighting is slow, so a finished call's rendered text is kept until the selection or its output changes.
    cache: Cache,
    // The Enter view: one call full-screen with metadata, scrolled on its own.
    view_open: bool,
    view_scroll: u16,
    view_cache: Cache,
    // Some while the user is typing a search in the details view; `query` is the committed one.
    search_input: Option<String>,
    query: String,
    jump: Option<Jump>,
    // The row the last jump landed on, so n/N step from there instead of from the scroll position.
    hit_row: Option<usize>,
    hit_label: String,
    // A short confirmation (copied, nothing to copy) that replaces the key hints for a moment.
    toast: Option<(String, Instant)>,
    // Questions asked about a row from the details view, keyed by row; answers arrive from a thread.
    asks: HashMap<usize, Ask>,
    // Some while the user is typing a question.
    input: Option<String>,
    tx: Sender<Reply>,
    rx: Receiver<Reply>,
    // The chat chooser popup, and which built-in theme the `t` key is on (None for a theme loaded from a file).
    picker: Option<Picker>,
    // The list of failed, blocked and interrupted calls (`!`).
    problems: Option<Problems>,
    theme_index: Option<usize>,
    // Share of the screen the command list takes, whether the sides are swapped, and whether the panes stack.
    split: u16,
    swapped: bool,
    stacked: bool,
    follow: bool,
    running: bool,
}

impl App {
    fn new(path: PathBuf, settings: &Settings, look: Look, theme_index: Option<usize>) -> Self {
        let (tx, rx) = mpsc::channel();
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
            search_input: None,
            query: String::new(),
            jump: None,
            hit_row: None,
            hit_label: String::new(),
            toast: None,
            asks: HashMap::new(),
            input: None,
            tx,
            rx,
            picker: None,
            problems: None,
            theme_index,
            split: settings.split(),
            swapped: settings.swapped.unwrap_or(false),
            stacked: settings.stacked.unwrap_or(false),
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
            while let Ok((index, result)) = self.rx.try_recv() {
                self.on_reply(index, result);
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
        if let Some(picker) = self.picker.as_mut() {
            picker.draw(frame, frame.area(), &self.look);
        }
        if let Some(problems) = self.problems.as_mut() {
            problems.draw(frame, frame.area(), &self.look);
        }
    }

    fn framed(&self, title: String) -> Block<'static> {
        Block::bordered()
            .border_style(Style::new().fg(self.look.theme.dim.color()))
            .title(title.bold())
    }

    fn render_panes(&mut self, frame: &mut Frame, main: Rect) {
        let direction = if self.stacked {
            Direction::Vertical
        } else {
            Direction::Horizontal
        };
        let first = if self.swapped {
            100 - self.split
        } else {
            self.split
        };
        let [a, b] = Layout::new(
            direction,
            [
                Constraint::Percentage(first),
                Constraint::Percentage(100 - first),
            ],
        )
        .areas(main);
        let (left, right) = if self.swapped { (b, a) } else { (a, b) };

        let items: Vec<ListItem> = self.calls.list.iter().map(|c| row(c, &self.look)).collect();
        let problems = problems::count(&self.calls.list);
        let flagged = if problems > 0 {
            format!(" · {} {problems}", self.look.icons.warn)
        } else {
            String::new()
        };
        let title = format!(
            " {}{flagged} ",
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
                let key = (selected.unwrap_or(0), call.output.len(), right.width);
                let width = usize::from(right.width.saturating_sub(2));
                cached(&mut self.cache, key, cacheable, || {
                    rows::wrap(detail_text(call, live, &self.hl, &self.look, width), width)
                })
            }
            None => Text::from("no calls yet").dim(),
        };
        let max_scroll = overflow(&detail, right);
        self.scroll = if is_live && self.pin {
            max_scroll
        } else {
            self.scroll.min(max_scroll)
        };
        frame.render_widget(
            Paragraph::new(detail)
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
        let area = Rect {
            width: area.width.min(VIEW_MAX_WIDTH),
            ..area
        };
        let live = live_output(call);
        let cacheable = live.is_none() && call.status != Status::Running;
        let key = (index, call.output.len(), area.width);
        let width = usize::from(area.width.saturating_sub(2));
        let mut text = cached(&mut self.view_cache, key, cacheable, || {
            rows::wrap(view_text(call, live, &self.hl, &self.look, width), width)
        });
        // The answer is not cached: it changes when a reply lands, and it is short.
        if let Some(ask) = self.asks.get(&index) {
            let answer = Text::from(ask_lines(ask, width, &self.hl, &self.look));
            text.lines.extend(rows::wrap(answer, width).lines);
        }
        let title = format!(
            " {}{} · details ",
            self.look.icons.tool(&call.name),
            call.name
        );
        if let Some(jump) = self.jump.take() {
            self.jump_to(&text, jump);
        }
        rows::mark(&mut text, &self.query);
        self.view_scroll = self.view_scroll.min(overflow(&text, area));
        frame.render_widget(
            Paragraph::new(text)
                .block(self.framed(title))
                .scroll((self.view_scroll, 0)),
            area,
        );
    }

    // Moves to the next (or previous) search match or error row, wrapping around at the ends.
    fn jump_to(&mut self, text: &Text<'static>, jump: Jump) {
        let (targets, forward, what) = match jump {
            Jump::Search { forward } => (
                rows::find(text, |l| rows::contains_ci(l, &self.query)),
                forward,
                "match",
            ),
            Jump::Error { forward } => (rows::find(text, shape::is_error), forward, "error"),
        };
        let top = usize::from(self.view_scroll);
        let found = if forward {
            targets
                .iter()
                .position(|&r| self.hit_row.map_or(r >= top, |h| r > h))
                .or(if targets.is_empty() { None } else { Some(0) })
        } else {
            targets
                .iter()
                .rposition(|&r| self.hit_row.map_or(r < top, |h| r < h))
                .or(targets.len().checked_sub(1))
        };
        let Some(at) = found else {
            self.hit_row = None;
            self.hit_label = format!("no {what}");
            return;
        };
        self.hit_row = Some(targets[at]);
        self.hit_label = format!("{what} {}/{}", at + 1, targets.len());
        // Two rows of context above the hit.
        self.view_scroll = u16::try_from(targets[at].saturating_sub(2)).unwrap_or(u16::MAX);
    }

    fn render_footer(&self, frame: &mut Frame, footer: Rect) {
        if let Some(search) = &self.search_input {
            let line = format!("search › {search}▏  enter find · esc cancel");
            let style = Style::new().fg(self.look.theme.yellow.color());
            frame.render_widget(Paragraph::new(line).style(style), footer);
            return;
        }
        if let Some(input) = &self.input {
            // Sending is the one action that leaves the machine, so the prompt says so.
            let line = format!(
                "ask Claude (sends this call's command and output) › {input}▏  enter send · esc cancel"
            );
            let style = Style::new().fg(self.look.theme.yellow.color());
            frame.render_widget(Paragraph::new(line).style(style), footer);
            return;
        }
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
        let toast = self
            .toast
            .as_ref()
            .filter(|(_, at)| at.elapsed() < Duration::from_secs(TOAST_SECS));
        let hints = if let Some((message, _)) = toast {
            message.clone()
        } else if self.view_open {
            let found = if self.hit_label.is_empty() {
                String::new()
            } else {
                format!(" · [{}]", self.hit_label)
            };
            let query = if self.query.is_empty() {
                found
            } else {
                format!(" · /{}{found}", self.query)
            };
            format!(
                "esc back · j/k J/K g/G scroll · / search · n/N next · e/E error · y copy · a ask · p chats · t theme · v flow{query}"
            )
        } else {
            let follow = if self.follow { "follow" } else { "paused" };
            format!(
                "{} rows · {follow} · j/k move · enter details · f follow · [ ] resize · s swap · o stack · y copy · p chats · tab next chat · t theme · v flow · q quit",
                self.calls.list.len()
            )
        };
        // Hints come first so a narrow terminal clips the file name, not the keys.
        frame.render_widget(Paragraph::new(format!("{hints} · {context}")).dim(), footer);
    }

    fn on_key(&mut self, key: KeyEvent) {
        if key.modifiers == KeyModifiers::CONTROL && key.code == KeyCode::Char('c') {
            self.running = false;
        } else if self.picker.is_some() {
            self.on_picker_key(key);
        } else if self.problems.is_some() {
            self.on_problems_key(key);
        } else if self.view_open && self.input.is_some() {
            self.on_input_key(key.code);
        } else if self.view_open && self.search_input.is_some() {
            self.on_search_key(key.code);
        } else if self.view_open {
            self.on_view_key(key.code);
        } else {
            self.on_list_key(key.code);
        }
    }

    fn on_view_key(&mut self, code: KeyCode) {
        if self.on_global_key(code) {
            return;
        }
        match code {
            // Esc first clears an active search, then leaves the view.
            KeyCode::Esc if !self.query.is_empty() => {
                self.query.clear();
                self.hit_row = None;
                self.hit_label.clear();
            }
            KeyCode::Esc | KeyCode::Char('q') | KeyCode::Enter | KeyCode::Backspace => {
                self.view_open = false
            }
            KeyCode::Char('/') => self.search_input = Some(String::new()),
            KeyCode::Char('n') if !self.query.is_empty() => {
                self.jump = Some(Jump::Search { forward: true })
            }
            KeyCode::Char('N') if !self.query.is_empty() => {
                self.jump = Some(Jump::Search { forward: false })
            }
            KeyCode::Char('e') => self.jump = Some(Jump::Error { forward: true }),
            KeyCode::Char('E') => self.jump = Some(Jump::Error { forward: false }),
            KeyCode::Char('y') => self.copy_selected(),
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
            KeyCode::Char('a') => self.input = Some(String::new()),
            KeyCode::Char('g') => self.view_scroll = 0,
            // Clamped to the real end at render time.
            KeyCode::Char('G') => self.view_scroll = u16::MAX,
            _ => {}
        }
    }

    fn on_input_key(&mut self, code: KeyCode) {
        let Some(input) = self.input.as_mut() else {
            return;
        };
        match code {
            KeyCode::Esc => self.input = None,
            KeyCode::Enter => self.send_question(),
            KeyCode::Backspace => {
                input.pop();
            }
            KeyCode::Char(c) => input.push(c),
            _ => {}
        }
    }

    // Keys that mean the same in the list and in the details view: chat chooser, chat stepping, theme.
    fn on_global_key(&mut self, code: KeyCode) -> bool {
        match code {
            KeyCode::Char('p') => self.picker = Some(Picker::open(&self.path)),
            KeyCode::Char('!') => {
                self.problems = Some(Problems::open(&self.calls.list, self.state.selected()))
            }
            KeyCode::Tab => self.step_session(1),
            KeyCode::BackTab => self.step_session(-1),
            KeyCode::Char('t') => self.cycle_theme(),
            KeyCode::Char('v') => self.toggle_flow(),
            _ => return false,
        }
        true
    }

    fn on_picker_key(&mut self, key: KeyEvent) {
        match self.picker.as_mut().map(|p| p.key(key)) {
            Some(Outcome::Close) => self.picker = None,
            Some(Outcome::Open(path)) => {
                self.picker = None;
                self.switch_to(path);
            }
            _ => {}
        }
    }

    fn on_problems_key(&mut self, key: KeyEvent) {
        match self.problems.as_mut().map(|p| p.key(key)) {
            Some(problems::Outcome::Close) => self.problems = None,
            Some(problems::Outcome::Go(row)) => {
                self.problems = None;
                self.go_to(row);
            }
            _ => {}
        }
    }

    // Selects a row, leaving follow mode and any open details view so the call is what is on screen.
    fn go_to(&mut self, row: usize) {
        self.follow = false;
        self.view_open = false;
        self.state.select(Some(row));
    }

    // e / E in the list: the next or previous failed, blocked or interrupted call.
    fn step_problem(&mut self, forward: bool) {
        let from = self.state.selected().unwrap_or(0);
        match problems::step(&self.calls.list, from, forward) {
            Some(row) => self.go_to(row),
            None => self.toast = Some(("no problems in this chat".into(), Instant::now())),
        }
    }

    // Starts over on another transcript; the layout and theme stay as they are.
    fn switch_to(&mut self, path: PathBuf) {
        if path == self.path {
            return;
        }
        self.tailer = Tailer::new(path.clone());
        self.path = path;
        self.calls = Calls::default();
        self.state = ListState::default();
        self.scroll = 0;
        self.shown = None;
        self.pin = true;
        self.cache = None;
        self.view_cache = None;
        self.view_open = false;
        self.view_scroll = 0;
        self.asks.clear();
        self.input = None;
        self.search_input = None;
        self.query.clear();
        self.hit_row = None;
        self.hit_label.clear();
        self.follow = true;
    }

    // Steps through the chats newest to oldest: +1 is the next older one, -1 the next newer one.
    fn step_session(&mut self, delta: isize) {
        let all = tail::sessions();
        let here = all.iter().position(|s| s.path == self.path);
        // A file opened by path is not in the list; stepping then starts from the newest.
        let target = here.map_or(0, |i| i as isize + delta);
        let message = match usize::try_from(target).ok().and_then(|i| all.get(i)) {
            Some(session) => {
                let summary = tail::describe(&session.path);
                let (project, label) = (summary.project, summary.label);
                self.switch_to(session.path.clone());
                format!("chat {}/{} · {project} · {label}", target + 1, all.len())
            }
            None if target < 0 => "already on the newest chat".to_string(),
            None => "already on the oldest chat".to_string(),
        };
        self.toast = Some((message, Instant::now()));
    }

    // Remembers the layout, flow view and built-in theme for the next run.
    fn save_settings(&self) {
        Settings {
            theme: self.theme_index.map(|i| Theme::NAMES[i].to_string()),
            split: Some(self.split),
            swapped: Some(self.swapped),
            stacked: Some(self.stacked),
            flow: Some(self.look.flow),
        }
        .save();
    }

    // Flow view on: pipelines as a rail and CI logs with a step strip. Off: the plain command and cleaned log.
    fn toggle_flow(&mut self) {
        self.look.flow = !self.look.flow;
        self.cache = None;
        self.view_cache = None;
        let state = if self.look.flow { "on" } else { "off" };
        self.toast = Some((format!("flow view {state}"), Instant::now()));
        self.save_settings();
    }

    fn cycle_theme(&mut self) {
        let next = self.theme_index.map_or(0, |i| (i + 1) % Theme::NAMES.len());
        let name = Theme::NAMES[next];
        let Some(theme) = Theme::builtin(name) else {
            return;
        };
        self.theme_index = Some(next);
        self.look.theme = theme;
        self.hl = Highlighter::new(&self.look.theme);
        // Cached text carries the old colors.
        self.cache = None;
        self.view_cache = None;
        self.toast = Some((format!("theme: {name}"), Instant::now()));
        self.save_settings();
    }

    fn on_search_key(&mut self, code: KeyCode) {
        let Some(input) = self.search_input.as_mut() else {
            return;
        };
        match code {
            KeyCode::Esc => self.search_input = None,
            KeyCode::Enter => {
                self.query = self.search_input.take().unwrap_or_default();
                self.hit_row = None;
                self.hit_label.clear();
                if !self.query.is_empty() {
                    self.jump = Some(Jump::Search { forward: true });
                }
            }
            KeyCode::Backspace => {
                input.pop();
            }
            KeyCode::Char(c) => input.push(c),
            _ => {}
        }
    }

    // Puts the selected call's output on the clipboard through the terminal (OSC 52).
    fn copy_selected(&mut self) {
        let call = self.state.selected().and_then(|i| self.calls.list.get(i));
        let mut text = call.map(|c| c.output.clone()).unwrap_or_default();
        if let Some(call) = call
            && !call.stderr.is_empty()
        {
            text.push('\n');
            text.push_str(&call.stderr);
        }
        let message = if text.is_empty() {
            "nothing to copy".to_string()
        } else {
            let cut = (0..=COPY_MAX_BYTES.min(text.len()))
                .rev()
                .find(|&n| text.is_char_boundary(n))
                .unwrap_or(0);
            let sent = &text[..cut];
            let mut out = std::io::stdout();
            let _ = out
                .write_all(rows::copy_sequence(sent).as_bytes())
                .and_then(|()| out.flush());
            let lines = sent.lines().count();
            if cut < text.len() {
                format!("copied the first {lines} lines (output too large for the clipboard)")
            } else {
                format!("copied {lines} lines")
            }
        };
        self.toast = Some((message, Instant::now()));
    }

    fn send_question(&mut self) {
        let typed = self.input.take().unwrap_or_default();
        let question = match typed.trim() {
            "" => ask::DEFAULT_QUESTION.to_string(),
            text => text.to_string(),
        };
        let Some(index) = self.state.selected() else {
            return;
        };
        let Some(call) = self.calls.list.get(index) else {
            return;
        };
        let prompt = ask::prompt(call, &question);
        self.asks.insert(index, Ask::Pending { question });
        ask::spawn(index, prompt, self.tx.clone());
    }

    fn on_reply(&mut self, index: usize, result: Result<String, String>) {
        let Some(Ask::Pending { question }) = self.asks.remove(&index) else {
            return;
        };
        let ask = match result {
            Ok(answer) => Ask::Done { question, answer },
            Err(error) => Ask::Failed { question, error },
        };
        self.asks.insert(index, ask);
        // The answer sits at the end of the view; bring it into sight.
        if self.view_open && self.state.selected() == Some(index) {
            self.view_scroll = u16::MAX;
        }
    }

    fn on_list_key(&mut self, code: KeyCode) {
        if self.on_global_key(code) {
            return;
        }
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
            KeyCode::Char('y') => self.copy_selected(),
            KeyCode::Char('e') => self.step_problem(true),
            KeyCode::Char('E') => self.step_problem(false),
            KeyCode::Char('[') => {
                self.split = self.split.saturating_sub(5).max(MIN_SPLIT);
                self.save_settings();
            }
            KeyCode::Char(']') => {
                self.split = (self.split + 5).min(MAX_SPLIT);
                self.save_settings();
            }
            KeyCode::Char('s') => {
                self.swapped = !self.swapped;
                self.save_settings();
            }
            KeyCode::Char('o') => {
                self.stacked = !self.stacked;
                self.save_settings();
            }
            KeyCode::Enter if self.state.selected().is_some() => {
                // New rows must not swap the call out from under an open view.
                self.follow = false;
                self.view_scroll = 0;
                self.query.clear();
                self.hit_row = None;
                self.hit_label.clear();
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
    key: (usize, usize, u16),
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

// Rows beyond the visible height, so scrolling can stop at the real end.
fn overflow(text: &Text<'static>, area: Rect) -> u16 {
    let inner = area.inner(Margin::new(1, 1));
    text.lines
        .len()
        .saturating_sub(inner.height as usize)
        .min(u16::MAX as usize) as u16
}
