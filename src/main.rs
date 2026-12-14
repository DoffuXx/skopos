mod agents;
mod ask;
mod cost;
mod export;
mod flow;
mod header;
mod help;
mod highlight;
mod icons;
mod json;
mod mask;
mod md;
mod palette;
mod parse;
mod picker;
mod pipeline;
mod problems;
mod rows;
mod settings;
mod shape;
mod stats;
mod style;
mod tail;
mod theme;
mod ui;

use agents::AgentFiles;
use ask::{Ask, Reply};
use color_eyre::eyre::eyre;
use crossterm::{
    event::{
        self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyEvent, KeyEventKind,
        KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
    },
    execute,
};
use help::Help;
use highlight::Highlighter;
use icons::Icons;
use palette::Palette;
use parse::{Call, Calls, Status};
use picker::{Outcome, Picker, contains};
use problems::Problems;
use ratatui::{
    DefaultTerminal, Frame,
    layout::{Constraint, Direction, Layout, Margin, Rect},
    style::{Modifier, Style, Stylize},
    text::{Line, Span, Text},
    widgets::{
        Block, List, ListItem, ListState, Paragraph, Scrollbar, ScrollbarOrientation,
        ScrollbarState,
    },
};
use settings::{MAX_SPLIT, MIN_SPLIT, Settings};
use std::{
    collections::{HashMap, HashSet},
    io::Write,
    path::PathBuf,
    sync::mpsc::{self, Receiver, Sender},
    time::{Duration, Instant},
};
use tail::{LiveOutput, Tailer};
use theme::Theme;
use ui::{Look, agent_note, ask_lines, detail_text, row, view_text};
use unicode_width::UnicodeWidthStr;

const SCROLL_STEP: u16 = 10;
// Past this a line of text is too long to scan; the details view stops stretching on a wide terminal.
const VIEW_MAX_WIDTH: u16 = 140;
const TOAST_SECS: u64 = 3;
const DOUBLE_CLICK: Duration = Duration::from_millis(400);
// A wheel notch scrolls the output pane this many rows.
const WHEEL_ROWS: i16 = 3;
// Terminals cap how much a clipboard escape may carry (often ~100 KB).
const COPY_MAX_BYTES: usize = 90_000;
// Only the end of a background log matters; this bounds the per-frame read.
const LIVE_TAIL_BYTES: u64 = 64 * 1024;

const USAGE: &str = "usage: skopos [--plain] [--theme NAME|FILE] [SESSION.jsonl]

  --no-mouse     leave the mouse to the terminal (text selection) instead of click and wheel support
  --plain        standard Unicode icons instead of Nerd Font glyphs (or SKOPOS_ICONS=plain)
  --theme X      a built-in (default, gruvbox, nord, dracula, tokyo-night, catppuccin, solarized-dark,
                 solarized-light, one-dark) or a TOML file (or SKOPOS_THEME); with neither,
                 ~/.config/skopos/theme.toml is used if present. Press t to cycle the built-ins.

With no session file, the newest transcript in ~/.claude/projects is followed.";

struct Options {
    path: Option<PathBuf>,
    plain: bool,
    no_mouse: bool,
    theme: Option<String>,
}

fn parse_args(args: impl IntoIterator<Item = String>) -> Result<Option<Options>, String> {
    let mut options = Options {
        path: None,
        plain: std::env::var("SKOPOS_ICONS").is_ok_and(|v| v == "plain"),
        no_mouse: std::env::var("SKOPOS_MOUSE").is_ok_and(|v| v == "off"),
        theme: std::env::var("SKOPOS_THEME").ok().filter(|v| !v.is_empty()),
    };
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => return Ok(None),
            "--plain" => options.plain = true,
            "--no-mouse" => options.no_mouse = true,
            "--theme" => {
                options.theme = Some(args.next().ok_or("--theme needs a value")?);
            }
            flag if flag.starts_with('-') => return Err(format!("unknown option {flag}")),
            _ => options.path = Some(PathBuf::from(arg)),
        }
    }
    Ok(Some(options))
}

// A short name for a chat's tab: its title, or the first prompt.
fn tab_name(path: &std::path::Path) -> String {
    let label = tail::describe(path).label;
    match label.char_indices().nth(18) {
        Some((cut, _)) => format!("{}…", &label[..cut]),
        None => label,
    }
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
    let mouse = !options.no_mouse && settings.mouse.unwrap_or(true);
    if mouse {
        let _ = execute!(std::io::stdout(), EnableMouseCapture);
    }
    // ratatui restores the screen on a panic but knows nothing about the mouse; without this a crash leaves the
    // terminal printing escape codes for every mouse move.
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = execute!(std::io::stdout(), DisableMouseCapture);
        previous(info);
    }));
    let look = Look {
        icons,
        theme,
        flow: settings.flow.unwrap_or(true),
    };
    let mut app = App::new(path, &settings, look, theme_index);
    app.mouse = mouse;
    let result = app.run(terminal);
    let _ = execute!(std::io::stdout(), DisableMouseCapture);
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
    // Open chats as (file, short name); the one being shown is `path`. Switching reloads that chat from its file.
    tabs: Vec<(PathBuf, String)>,
    // Where the tab strip was last drawn, for clicks: its row and each tab's column range.
    tab_row: u16,
    tab_cells: Vec<(u16, u16)>,
    // How many calls there were when the list last followed the newest, to count what arrived while paused.
    followed_len: usize,
    // Where each chat was left (the selected call), so coming back to its tab lands there.
    left_at: HashMap<PathBuf, String>,
    // The call to select once it has been read back in after a tab switch.
    resume: Option<String>,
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
    // The list filter being typed; the applied one lives in `calls.filter`.
    filter_input: Option<String>,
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
    help: Option<Help>,
    palette: Option<Palette>,
    // Frames drawn, for the spinner.
    tick: usize,
    // Subagent logs beside the session file, and the calls whose fold state the user flipped.
    agents: AgentFiles,
    toggled: HashSet<String>,
    // First list row on screen, kept between frames so scrolling is stable.
    list_offset: usize,
    // Mouse capture on or off, where the panes were last drawn (for hit-testing), and the last click for double-click.
    mouse: bool,
    list_area: Rect,
    output_area: Rect,
    last_click: Option<(Instant, usize)>,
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
        let tabs = vec![(path.clone(), tab_name(&path))];
        Self {
            agents: AgentFiles::new(&path),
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
            filter_input: None,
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
            help: None,
            palette: None,
            tabs,
            tab_row: 0,
            tab_cells: Vec::new(),
            followed_len: 0,
            left_at: HashMap::new(),
            resume: None,
            tick: 0,
            toggled: HashSet::new(),
            list_offset: 0,
            mouse: false,
            list_area: Rect::default(),
            output_area: Rect::default(),
            last_click: None,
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
            let update = self.agents.poll();
            for (id, meta) in update.agents {
                self.calls.register_agent(&id, meta);
            }
            for line in update.lines {
                self.calls.feed(&line);
            }
            while let Ok((index, result)) = self.rx.try_recv() {
                self.on_reply(index, result);
            }
            // Back on a tab: wait for the call it was left on to be read in, then stay there.
            if let Some(id) = &self.resume {
                if let Some(index) = self.calls.list.iter().position(|c| c.id == *id) {
                    self.go_to(index);
                    self.resume = None;
                } else if self.tailer.progress().is_none() {
                    self.resume = None;
                    self.follow = true;
                }
            }
            if self.follow
                && self.resume.is_none()
                && let Some(last) = self.calls.rows(&self.toggled).last()
            {
                self.state.select(Some(last.index));
            }
            if self.follow {
                self.followed_len = self.calls.list.len();
            }
            terminal.draw(|frame| self.render(frame))?;
            // While the file is still being read there is no waiting: the next chunk is due.
            let wait = if self.tailer.progress().is_some() {
                Duration::ZERO
            } else {
                Duration::from_millis(250)
            };
            if event::poll(wait)? {
                match event::read()? {
                    // Press only; release events would double every keystroke.
                    Event::Key(key) if key.kind == KeyEventKind::Press => self.on_key(key),
                    Event::Mouse(mouse) if self.mouse => self.on_mouse(mouse),
                    _ => {}
                }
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
        let strip = u16::from(self.tabs.len() > 1);
        let [tab_strip, main, footer] = Layout::vertical([
            Constraint::Length(strip),
            Constraint::Min(0),
            Constraint::Length(1),
        ])
        .areas(frame.area());
        if strip > 0 {
            let names: Vec<&str> = self.tabs.iter().map(|(_, n)| n.as_str()).collect();
            let at = self.tabs.iter().position(|(p, _)| *p == self.path);
            let (line, cells) = header::tabs(&names, at, &self.look, tab_strip.x);
            frame.render_widget(line, tab_strip);
            self.tab_row = tab_strip.y;
            self.tab_cells = cells;
        }
        self.tick = self.tick.wrapping_add(1);
        let corner = header::corner(&self.calls, &self.look, self.tick);
        if self.view_open {
            self.render_view(frame, main, corner);
        } else {
            self.render_panes(frame, main, corner);
        }
        self.render_footer(frame, footer);
        if self.picker.is_some()
            || self.problems.is_some()
            || self.help.is_some()
            || self.palette.is_some()
        {
            style::backdrop(frame);
        }
        if let Some(picker) = self.picker.as_mut() {
            picker.draw(frame, frame.area(), &self.look);
        }
        if let Some(problems) = self.problems.as_mut() {
            problems.draw(frame, frame.area(), &self.look);
        }
        if let Some(help) = self.help.as_mut() {
            help.draw(frame, frame.area(), &self.look);
        }
        if let Some(palette) = &self.palette {
            palette.draw(frame, frame.area(), &self.look);
        }
    }

    // A pane frame; the corner (cost, model, live call) is left out when the title and it would not both fit.
    fn framed(
        &self,
        title: String,
        focused: bool,
        corner: Option<Line<'static>>,
        width: u16,
    ) -> Block<'static> {
        let room = usize::from(width).saturating_sub(title.width() + 6);
        let corner = corner.filter(|c| c.width() <= room);
        style::panel(&self.look.theme, title, focused, corner)
    }

    fn render_panes(&mut self, frame: &mut Frame, main: Rect, corner: Option<Line<'static>>) {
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
        let rows = self.calls.rows(&self.toggled);
        // A selected call that got folded away (its subagent finished) moves to the call that owns it.
        if let Some(selected) = self.state.selected()
            && !rows.iter().any(|r| r.index == selected)
            && let Some(parent) = self.calls.parent_of(selected)
        {
            self.state.select(Some(parent));
        } else if let Some(first) = rows.first()
            && self
                .state
                .selected()
                .is_some_and(|s| !rows.iter().any(|r| r.index == s))
        {
            // A filter hid the selected call.
            self.state.select(Some(first.index));
        }
        let agents = self.calls.agent_infos();
        // The frame takes two columns and the padding two more.
        let list_width = usize::from(left.width.saturating_sub(4));
        let items: Vec<ListItem> = rows
            .iter()
            .map(|r| {
                let note = agents.get(&r.index).map(|a| agent_note(a, &self.look));
                row(
                    &self.calls.list[r.index],
                    &self.look,
                    r,
                    note.as_deref(),
                    list_width,
                )
            })
            .collect();
        let problems = problems::count(&self.calls.list);
        let flagged = if problems > 0 {
            format!(" · {} {problems}", self.look.icons.warn)
        } else {
            String::new()
        };
        let filtered = if self.calls.filter.is_empty() {
            String::new()
        } else {
            format!(" · /{}", self.calls.filter)
        };
        let title = format!(
            " {}{flagged}{filtered} ",
            self.calls.meta.title.as_deref().unwrap_or("commands")
        );
        // The info sits on the top-right pane (the right one side by side, the upper one stacked), or on the other
        // pane when that one is too narrow for it.
        let wants_list = self.stacked != self.swapped;
        let fits_list = corner
            .as_ref()
            .is_some_and(|c| c.width() + title.width() + 6 <= usize::from(left.width));
        let (list_corner, output_corner) = if wants_list && fits_list {
            (corner, None)
        } else {
            (None, corner)
        };
        let list = List::new(items)
            .block(self.framed(title, true, list_corner, left.width))
            .highlight_style(style::selected(&self.look.theme));
        // The display position of the selection; `self.state` holds the call index, which is not the same
        // once subagent calls are nested or folded.
        let at = self
            .state
            .selected()
            .and_then(|s| rows.iter().position(|r| r.index == s));
        let mut shown = ListState::default()
            .with_offset(self.list_offset)
            .with_selected(at);
        frame.render_stateful_widget(list, left, &mut shown);
        self.list_offset = shown.offset();
        if rows.is_empty() {
            let message = if self.calls.filter.is_empty() {
                "waiting for calls…".to_string()
            } else {
                format!("no call matches /{}", self.calls.filter)
            };
            let inner = self
                .framed(String::new(), true, None, left.width)
                .inner(left);
            frame.render_widget(Paragraph::new(message).style(style::muted()), inner);
        }
        if let Some(at) = at {
            let inner = self
                .framed(String::new(), true, None, left.width)
                .inner(left);
            style::round_selection(
                frame,
                &self.look,
                inner,
                at.saturating_sub(self.list_offset),
            );
        }
        self.list_area = left;
        self.output_area = right;
        scrollbar(
            frame,
            left,
            rows.len(),
            usize::from(left.height.saturating_sub(2)),
            self.list_offset,
            &self.look,
        );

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
                let agent = selected.and_then(|i| agents.get(&i));
                // Running and live calls change every frame, so only finished ones are cached. So does a
                // subagent that is still working.
                let cacheable = live.is_none()
                    && call.status != Status::Running
                    && !agent.is_some_and(|a| a.running);
                let key = (selected.unwrap_or(0), call.output.len(), right.width);
                let width = usize::from(right.width.saturating_sub(4));
                cached(&mut self.cache, key, cacheable, || {
                    rows::wrap(
                        detail_text(call, live, &self.hl, &self.look, width, agent),
                        width,
                    )
                })
            }
            None => Text::from(vec![
                Line::raw(""),
                Line::from("Waiting for Claude Code…").dim(),
                Line::from("New calls appear here as they happen.").dim(),
            ]),
        };
        let max_scroll = overflow(&detail, right);
        self.scroll = if is_live && self.pin {
            max_scroll
        } else {
            self.scroll.min(max_scroll)
        };
        let total = detail.lines.len();
        frame.render_widget(
            Paragraph::new(detail)
                .block(self.framed(" output ".into(), false, output_corner, right.width))
                .scroll((self.scroll, 0)),
            right,
        );
        scrollbar(
            frame,
            right,
            total,
            usize::from(right.height.saturating_sub(2)),
            usize::from(self.scroll),
            &self.look,
        );
    }

    fn render_view(&mut self, frame: &mut Frame, area: Rect, corner: Option<Line<'static>>) {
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
        let agents = self.calls.agent_infos();
        let agent = agents.get(&index);
        let cacheable =
            live.is_none() && call.status != Status::Running && !agent.is_some_and(|a| a.running);
        let key = (index, call.output.len(), area.width);
        let width = usize::from(area.width.saturating_sub(4));
        let mut text = cached(&mut self.view_cache, key, cacheable, || {
            rows::wrap(
                view_text(call, live, &self.hl, &self.look, width, agent),
                width,
            )
        });
        // The answer is not cached: it changes when a reply lands, and it is short.
        if let Some(ask) = self.asks.get(&index) {
            let answer = Text::from(ask_lines(ask, width, &self.hl, &self.look));
            text.lines.extend(rows::wrap(answer, width).lines);
        }
        let title = format!(" {}{} · details ", self.look.icons.call(call), call.name);
        if let Some(jump) = self.jump.take() {
            self.jump_to(&text, jump);
        }
        rows::mark(
            &mut text,
            &self.query,
            style::search_match(&self.look.theme),
        );
        self.view_scroll = self.view_scroll.min(overflow(&text, area));
        let total = text.lines.len();
        frame.render_widget(
            Paragraph::new(text)
                .block(self.framed(title, true, corner, area.width))
                .scroll((self.view_scroll, 0)),
            area,
        );
        scrollbar(
            frame,
            area,
            total,
            usize::from(area.height.saturating_sub(2)),
            usize::from(self.view_scroll),
            &self.look,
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
            let style = style::tone(&self.look.theme, style::Tone::Key);
            frame.render_widget(Paragraph::new(line).style(style), footer);
            return;
        }
        if let Some(filter) = &self.filter_input {
            let line =
                format!("filter › {filter}▏  enter keep · esc clear · out:word searches output");
            let style = style::tone(&self.look.theme, style::Tone::Key);
            frame.render_widget(Paragraph::new(line).style(style), footer);
            return;
        }
        if let Some(input) = &self.input {
            // Sending is the one action that leaves the machine, so the prompt says so.
            let line = format!(
                "ask Claude (sends this call's command and output) › {input}▏  enter send · esc cancel"
            );
            let style = style::tone(&self.look.theme, style::Tone::Key);
            frame.render_widget(Paragraph::new(line).style(style), footer);
            return;
        }
        let toast = self
            .toast
            .as_ref()
            .filter(|(_, at)| at.elapsed() < Duration::from_secs(TOAST_SECS));
        let right = self.stats(usize::from(footer.width) / 2);
        let [left_area, right_area] = Layout::horizontal([
            Constraint::Min(0),
            Constraint::Length(right.width() as u16 + 1),
        ])
        .areas(footer);
        if let Some((message, _)) = toast {
            // The message is a pill on the right, so the key hints stay where they are.
            let pill = Line::from(vec![
                Span::styled(
                    format!(" {message} "),
                    Style::new()
                        .bg(self.look.theme.yellow.color())
                        .fg(style::ink(self.look.theme.yellow))
                        .add_modifier(Modifier::BOLD),
                ),
                Span::raw(" "),
            ])
            .right_aligned();
            let hints = fit_words(
                &self.hints(),
                usize::from(footer.width).saturating_sub(message.width() + 8),
            );
            frame.render_widget(
                Paragraph::new(style::hints(&self.look.theme, &hints)),
                left_area,
            );
            frame.render_widget(Paragraph::new(pill), footer);
            return;
        } else {
            let mut hints = self.hints();
            if let Some(percent) = self.tailer.progress() {
                hints.insert(0, format!("⟳ loading {percent}%"));
            }
            let hints = fit_words(&hints, usize::from(left_area.width).saturating_sub(4));
            frame.render_widget(
                Paragraph::new(style::hints(&self.look.theme, &hints)),
                left_area,
            );
        }
        frame.render_widget(
            Paragraph::new(right).style(style::muted()).right_aligned(),
            right_area,
        );
    }

    // The keys worth showing right now, most important first; the footer drops whole items from the end when
    // it is short of room, so a hint is never cut in half. Everything else is behind `?`.
    fn hints(&self) -> Vec<String> {
        if self.view_open {
            let mut hints = Vec::new();
            if !self.query.is_empty() {
                let found = if self.hit_label.is_empty() {
                    String::new()
                } else {
                    format!(" [{}]", self.hit_label)
                };
                hints.push(format!("/{}{found}", self.query));
            }
            hints.extend(
                [
                    "esc back",
                    "? help",
                    "j/k scroll",
                    "/ search",
                    "n/N next",
                    "e/E error",
                    "y copy",
                ]
                .map(String::from),
            );
            hints
        } else {
            let arrived = self.calls.list.len().saturating_sub(self.followed_len);
            let follow = if self.follow {
                "follow".to_string()
            } else if arrived > 0 {
                format!("paused · {arrived} new")
            } else {
                "paused".to_string()
            };
            let mut hints: Vec<String> = [
                "? help",
                "j/k move",
                "enter details",
                "/ filter",
                "! problems",
                "p chats",
                "q quit",
            ]
            .map(String::from)
            .into();
            // With several chats open, say how to close one.
            if self.tabs.len() > 1 {
                hints.insert(hints.len() - 1, "w close tab".to_string());
            }
            hints.push(format!("{} rows", self.calls.list.len()));
            hints.push(follow);
            hints
        }
    }

    // Right side of the footer, most useful first; whatever does not fit in `budget` columns is dropped.
    fn stats(&self, budget: usize) -> String {
        let (meta, icons) = (&self.calls.meta, &self.look.icons);
        let usage = meta.usage;
        let mut parts: Vec<String> = Vec::new();
        if usage.tokens.total() > 0 {
            let t = usage.tokens;
            parts.push(format!(
                "↑{} ↓{} ⚡{}",
                cost::short_count(t.input + t.cache_write),
                cost::short_count(t.output),
                cost::short_count(t.cache_read)
            ));
        }
        // The failed-call count lives in the list title and the chat's file name in its tab, so neither repeats here.
        if let Some(branch) = &meta.branch {
            parts.push(format!("{}{branch}", icons.branch));
        }
        let mut shown = String::new();
        for part in parts {
            let next = if shown.is_empty() {
                part
            } else {
                format!("{shown} · {part}")
            };
            if next.width() > budget {
                break;
            }
            shown = next;
        }
        shown
    }

    fn on_key(&mut self, key: KeyEvent) {
        if key.modifiers == KeyModifiers::CONTROL && key.code == KeyCode::Char('c') {
            self.running = false;
        } else if let Some(help) = self.help.as_mut() {
            if help.key(key) {
                self.help = None;
            }
        } else if self.palette.is_some() {
            self.on_palette_key(key);
        } else if self.picker.is_some() {
            self.on_picker_key(key);
        } else if self.problems.is_some() {
            self.on_problems_key(key);
        } else if !self.view_open && self.filter_input.is_some() {
            self.on_filter_key(key.code);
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

    fn on_palette_key(&mut self, key: KeyEvent) {
        let Some(palette) = self.palette.as_mut() else {
            return;
        };
        match palette.key(key) {
            palette::Outcome::Stay => {}
            palette::Outcome::Close => self.palette = None,
            palette::Outcome::Run(c) => {
                self.palette = None;
                self.on_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
            }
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

    // The prompt whose turn used the most tokens; leaves follow so the view stays there.
    fn go_to_heaviest(&mut self) {
        let Some(&index) = self.calls.heaviest_turns(1).first() else {
            self.toast = Some(("no turn with tokens yet".to_string(), Instant::now()));
            return;
        };
        self.follow = false;
        self.state.select(Some(index));
    }

    // Keys that mean the same in the list and in the details view: chat chooser, chat stepping, theme.
    fn on_global_key(&mut self, code: KeyCode) -> bool {
        match code {
            KeyCode::Char('p') => self.picker = Some(Picker::open(&self.path)),
            KeyCode::Char('?') => self.help = Some(Help::new()),
            KeyCode::Char(':') => self.palette = Some(Palette::default()),
            KeyCode::Char('Y') => self.copy_turn(),
            KeyCode::Char('i') => {
                self.help = Some(Help::with("session", stats::lines(&self.calls, &self.look)))
            }
            KeyCode::Char('u') => self.go_to_heaviest(),
            KeyCode::Char('!') => {
                self.problems = Some(Problems::open(&self.calls.list, self.state.selected()))
            }
            KeyCode::Tab => self.step_session(1),
            KeyCode::BackTab => self.step_session(-1),
            KeyCode::Char('L') => self.step_tab(1),
            KeyCode::Char('H') => self.step_tab(-1),
            KeyCode::Char('w') => self.close_tab(),
            KeyCode::Char('t') => self.cycle_theme(),
            KeyCode::Char('v') => self.toggle_flow(),
            KeyCode::Char('m') => self.toggle_mouse(),
            _ => return false,
        }
        true
    }

    fn on_picker_key(&mut self, key: KeyEvent) {
        match self.picker.as_mut().map(|p| p.key(key)) {
            Some(Outcome::Close) => self.picker = None,
            Some(Outcome::Open(path)) => {
                self.picker = None;
                self.open_chat(path, true);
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

    // Moves the selection by `delta` rows of what is shown, so folded subagent calls are skipped over.
    fn select_relative(&mut self, delta: isize) {
        self.follow = false;
        let rows = self.calls.rows(&self.toggled);
        if rows.is_empty() {
            return;
        }
        let here = self
            .state
            .selected()
            .and_then(|s| rows.iter().position(|r| r.index == s))
            .unwrap_or(0);
        let next = here.saturating_add_signed(delta).min(rows.len() - 1);
        self.state.select(Some(rows[next].index));
    }

    // h folds the selected call's subagent (from one of its calls, it moves up to the parent first); l unfolds it.
    fn fold(&mut self, collapse: bool) {
        let Some(selected) = self.state.selected() else {
            return;
        };
        // Inside a subagent or a run the fold is the parent's; anywhere else it is the call's own.
        let target = self.calls.parent_of(selected).or(Some(selected));
        let Some(target) = target else {
            return;
        };
        let rows = self.calls.rows(&self.toggled);
        let Some(fold) = rows.iter().find(|r| r.index == target).and_then(|r| r.fold) else {
            return;
        };
        if fold.collapsed != collapse {
            self.flip_fold(target);
        }
        if collapse {
            self.state.select(Some(target));
        }
    }

    // The fold state of a call is its default (open while running, folded when done) flipped if it is in `toggled`.
    fn flip_fold(&mut self, call: usize) {
        let id = self.calls.list[call].id.clone();
        if !self.toggled.remove(&id) {
            self.toggled.insert(id);
        }
    }

    // Selects a row, leaving follow mode and any open details view so the call is what is on screen.
    fn go_to(&mut self, row: usize) {
        self.follow = false;
        // A call inside a folded subagent is only reachable once its parent is open.
        let hidden = !self
            .calls
            .rows(&self.toggled)
            .iter()
            .any(|r| r.index == row);
        if hidden && let Some(parent) = self.calls.parent_of(row) {
            self.flip_fold(parent);
        }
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
    // Shows a chat: in a new tab, or in place of the current one (stepping through the chats).
    fn open_chat(&mut self, path: PathBuf, new_tab: bool) {
        if !self.tabs.iter().any(|(p, _)| *p == path) {
            let entry = (path.clone(), tab_name(&path));
            match self.tabs.iter().position(|(p, _)| *p == self.path) {
                Some(here) if !new_tab => self.tabs[here] = entry,
                _ => self.tabs.push(entry),
            }
        }
        self.switch_to(path);
    }

    // Steps to the next (+1) or previous (-1) open tab, wrapping around.
    fn step_tab(&mut self, delta: isize) {
        let count = self.tabs.len() as isize;
        let here = self
            .tabs
            .iter()
            .position(|(p, _)| *p == self.path)
            .unwrap_or(0) as isize;
        let path = self.tabs[(here + delta).rem_euclid(count) as usize]
            .0
            .clone();
        self.switch_to(path);
    }

    // Closes the shown tab and moves to its neighbour; the last tab stays.
    fn close_tab(&mut self) {
        let here = self
            .tabs
            .iter()
            .position(|(p, _)| *p == self.path)
            .unwrap_or(0);
        self.close_tab_at(here);
    }

    // Closes tab `at`; if it is the one shown, the neighbour takes its place. The last tab stays.
    fn close_tab_at(&mut self, at: usize) {
        if self.tabs.len() < 2 || at >= self.tabs.len() {
            return;
        }
        let closing_shown = self.tabs[at].0 == self.path;
        let closed = self.tabs.remove(at).0;
        self.left_at.remove(&closed);
        if closing_shown {
            let path = self.tabs[at.min(self.tabs.len() - 1)].0.clone();
            self.switch_to(path);
        }
    }

    fn switch_to(&mut self, path: PathBuf) {
        if path == self.path {
            return;
        }
        if let Some(id) = self
            .state
            .selected()
            .and_then(|i| self.calls.list.get(i))
            .map(|c| c.id.clone())
            .filter(|_| !self.follow)
        {
            self.left_at.insert(self.path.clone(), id);
        }
        self.resume = self.left_at.get(&path).cloned();
        self.tailer = Tailer::new(path.clone());
        self.agents = AgentFiles::new(&path);
        self.toggled.clear();
        self.list_offset = 0;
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
        // A tab with a remembered place is not followed until that call has been read in.
        self.follow = self.resume.is_none();
        self.followed_len = 0;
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
                self.open_chat(session.path.clone(), false);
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
            mouse: Some(self.mouse),
        }
        .save();
    }

    fn open_details(&mut self) {
        // New rows must not swap the call out from under an open view.
        self.follow = false;
        self.view_scroll = 0;
        self.query.clear();
        self.hit_row = None;
        self.hit_label.clear();
        self.view_open = true;
    }

    // Mouse capture trades the terminal's own text selection for click and wheel support, so it can be switched off.
    fn toggle_mouse(&mut self) {
        self.mouse = !self.mouse;
        let _ = if self.mouse {
            execute!(std::io::stdout(), EnableMouseCapture)
        } else {
            execute!(std::io::stdout(), DisableMouseCapture)
        };
        let message = if self.mouse {
            "mouse on: click and wheel work"
        } else {
            "mouse off: the terminal can select text"
        };
        self.toast = Some((message.into(), Instant::now()));
        self.save_settings();
    }

    fn on_mouse(&mut self, mouse: MouseEvent) {
        let (col, row) = (mouse.column, mouse.row);
        let wheel: isize = match mouse.kind {
            MouseEventKind::ScrollDown => 1,
            MouseEventKind::ScrollUp => -1,
            _ => 0,
        };
        let click = mouse.kind == MouseEventKind::Down(MouseButton::Left);
        // A middle click on a tab closes it.
        if mouse.kind == MouseEventKind::Down(MouseButton::Middle)
            && row == self.tab_row
            && self.tabs.len() > 1
        {
            if let Some(at) = self
                .tab_cells
                .iter()
                .position(|&(a, b)| col >= a && col < b)
            {
                self.close_tab_at(at);
            }
            return;
        }
        if self.palette.is_some() {
            if click {
                self.palette = None;
            }
            return;
        }
        if let Some(help) = self.help.as_mut() {
            if wheel != 0 {
                help.scroll_by(WHEEL_ROWS * wheel as i16);
            } else if click && !help.contains(col, row) {
                self.help = None;
            }
            return;
        }
        if click && row == self.tab_row && self.tabs.len() > 1 {
            let hit = self
                .tab_cells
                .iter()
                .position(|&(a, b)| col >= a && col < b);
            if let Some(path) = hit.and_then(|i| self.tabs.get(i)).map(|(p, _)| p.clone()) {
                self.switch_to(path);
            }
            return;
        }
        if let Some(picker) = self.picker.as_mut() {
            if wheel != 0 {
                picker.scroll(wheel);
            } else if click {
                match picker.click(col, row) {
                    Outcome::Close => self.picker = None,
                    Outcome::Open(path) => {
                        self.picker = None;
                        self.switch_to(path);
                    }
                    Outcome::Stay => {}
                }
            }
            return;
        }
        if let Some(problems) = self.problems.as_mut() {
            if wheel != 0 {
                problems.scroll(wheel);
            } else if click {
                match problems.click(col, row) {
                    problems::Outcome::Close => self.problems = None,
                    problems::Outcome::Go(row) => {
                        self.problems = None;
                        self.go_to(row);
                    }
                    problems::Outcome::Stay => {}
                }
            }
            return;
        }
        if self.input.is_some() || self.search_input.is_some() {
            return;
        }
        if self.view_open {
            self.view_scroll = self
                .view_scroll
                .saturating_add_signed(WHEEL_ROWS * wheel as i16);
        } else if wheel != 0 {
            if contains(self.list_area, col, row) {
                self.select_relative(wheel);
            } else if contains(self.output_area, col, row) {
                self.pin = false;
                self.scroll = self.scroll.saturating_add_signed(WHEEL_ROWS * wheel as i16);
            }
        } else if click && contains(self.list_area, col, row) {
            self.click_row(row);
        }
    }

    // A click selects the row under the pointer; clicking the same row again quickly opens its details.
    fn click_row(&mut self, row: u16) {
        let inner = self.list_area.inner(Margin::new(1, 1));
        if row < inner.y {
            return;
        }
        let rows = self.calls.rows(&self.toggled);
        let Some(info) = rows.get(self.list_offset + usize::from(row - inner.y)) else {
            return;
        };
        let double = self
            .last_click
            .is_some_and(|(at, index)| index == info.index && at.elapsed() < DOUBLE_CLICK);
        self.follow = false;
        self.state.select(Some(info.index));
        self.last_click = Some((Instant::now(), info.index));
        if double {
            self.open_details();
        }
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

    // Typing narrows the list as you go; enter keeps the filter, esc clears it.
    fn on_filter_key(&mut self, code: KeyCode) {
        let Some(input) = self.filter_input.as_mut() else {
            return;
        };
        match code {
            KeyCode::Esc => {
                self.filter_input = None;
                self.calls.filter.clear();
            }
            KeyCode::Enter => self.filter_input = None,
            KeyCode::Backspace => {
                input.pop();
                self.calls.filter = input.clone();
            }
            KeyCode::Char(c) => {
                input.push(c);
                self.calls.filter = input.clone();
            }
            _ => {}
        }
        self.follow = false;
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
        self.copy_text(&text);
    }

    // The whole turn the selected call belongs to, as a Markdown log.
    fn copy_turn(&mut self) {
        let Some(index) = self.state.selected() else {
            return;
        };
        let log = export::turn(&self.calls.list, index);
        self.copy_text(&log);
    }

    fn copy_text(&mut self, text: &str) {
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
                format!("copied {lines} line{}", if lines == 1 { "" } else { "s" })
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
        match code {
            KeyCode::Esc if !self.calls.filter.is_empty() => self.calls.filter.clear(),
            KeyCode::Esc | KeyCode::Char('q') => self.running = false,
            KeyCode::Char('/') => self.filter_input = Some(self.calls.filter.clone()),
            KeyCode::Char('j') | KeyCode::Down => self.select_relative(1),
            KeyCode::Char('k') | KeyCode::Up => self.select_relative(-1),
            KeyCode::Char('g') => {
                self.follow = false;
                if let Some(first) = self.calls.rows(&self.toggled).first() {
                    self.state.select(Some(first.index));
                }
            }
            KeyCode::Char('h') => self.fold(true),
            KeyCode::Char('l') => self.fold(false),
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
            KeyCode::Enter if self.state.selected().is_some() => self.open_details(),
            _ => {}
        }
    }
}

// A thin bar on the pane's right border, shown only when there is more than fits.
fn scrollbar(
    frame: &mut Frame,
    area: Rect,
    total: usize,
    viewport: usize,
    position: usize,
    look: &Look,
) {
    if total <= viewport {
        return;
    }
    let scrollable = total - viewport;
    let mut state = ScrollbarState::new(scrollable)
        .viewport_content_length(viewport)
        .position(position.min(scrollable));
    let bar = Scrollbar::new(ScrollbarOrientation::VerticalRight)
        .begin_symbol(None)
        .end_symbol(None)
        .track_symbol(None)
        .thumb_symbol("┃")
        .style(Style::new().fg(look.theme.aqua.color()));
    frame.render_stateful_widget(bar, area.inner(Margin::new(0, 1)), &mut state);
}

// As many of the items as fit in `room` columns, joined with " · "; never part of one.
fn fit_words(items: &[String], room: usize) -> String {
    let mut shown = String::new();
    for item in items {
        let next = if shown.is_empty() {
            item.clone()
        } else {
            format!("{shown} · {item}")
        };
        if next.width() > room {
            break;
        }
        shown = next;
    }
    shown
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

#[cfg(test)]
mod tests {
    use super::fit_words;

    #[test]
    fn hints_drop_whole_items_from_the_end_never_part_of_one() {
        let items: Vec<String> = ["? help", "j/k move", "enter details", "q quit"]
            .map(String::from)
            .into();
        assert_eq!(
            fit_words(&items, 80),
            "? help · j/k move · enter details · q quit"
        );
        assert_eq!(fit_words(&items, 30), "? help · j/k move");
        assert_eq!(fit_words(&items, 6), "? help");
        assert_eq!(fit_words(&items, 3), "");
    }
}
