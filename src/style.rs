// Design tokens: every surface (panes, popups, header, tabs, footer, overlays) draws from these, so the look
// changes in one place and nothing invents its own colors, borders or spacing.
use crate::theme::{Rgb, Theme};
use ratatui::{
    layout::Rect,
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Padding},
};

// Spacing: columns of padding inside every frame, and the separators between inline pieces.
pub const PAD_X: u16 = 1;
pub const DOT: &str = " · ";

// What a color means, never which color it is.
#[derive(Clone, Copy)]
pub enum Tone {
    Accent,
    Key,
    Ok,
    Warn,
    Error,
}

pub fn tone(t: &Theme, tone: Tone) -> Style {
    let color = match tone {
        Tone::Accent => t.aqua,
        Tone::Key => t.yellow,
        Tone::Ok => t.green,
        Tone::Warn => t.orange,
        Tone::Error => t.red,
    };
    Style::new().fg(color.color())
}

pub fn muted() -> Style {
    Style::new().add_modifier(Modifier::DIM)
}

pub fn strong() -> Style {
    Style::new().add_modifier(Modifier::BOLD)
}

// Section headings inside a panel or popup.
pub fn heading(t: &Theme) -> Style {
    tone(t, Tone::Accent).add_modifier(Modifier::BOLD)
}

// The highlighted row of a list, and the shown tab.
pub fn selected(t: &Theme) -> Style {
    Style::new()
        .bg(t.selection.color())
        .add_modifier(Modifier::BOLD)
        // Dim narration would be unreadable on the selection color.
        .remove_modifier(Modifier::DIM)
}

// Text on a filled color: a dark shade of that color on a light one, a light shade on a dark one, so it reads on
// every theme without a color of its own.
pub fn ink(on: Rgb) -> Color {
    let Rgb(r, g, b) = on;
    let light = 0.299 * f64::from(r) + 0.587 * f64::from(g) + 0.114 * f64::from(b) > 140.0;
    let shade = |c: u8| if light { c / 6 } else { 255 - (255 - c) / 6 };
    Rgb(shade(r), shade(g), shade(b)).color()
}

// A search hit in the details view.
pub fn search_match(t: &Theme) -> Style {
    Style::new()
        .bg(t.yellow.color())
        .fg(ink(t.yellow))
        .add_modifier(Modifier::BOLD)
}

// A thin divider as wide as the text above it.
pub fn rule(t: &Theme, width: usize) -> Line<'static> {
    Line::styled("─".repeat(width), Style::new().fg(t.dim.color()))
}

// The frame of a pane: rounded, with room for the text. The pane in use has an accent border and the rest are
// quiet; `corner` is a right-aligned title for what the session is doing.
pub fn panel(
    t: &Theme,
    title: impl Into<String>,
    focused: bool,
    corner: Option<Line<'static>>,
) -> Block<'static> {
    let border = if focused {
        tone(t, Tone::Accent)
    } else {
        Style::new().fg(t.dim.color())
    };
    let mut block = Block::bordered()
        .border_type(BorderType::Rounded)
        .padding(Padding::horizontal(PAD_X))
        .border_style(border)
        .title(Span::styled(title.into(), strong()));
    if let Some(corner) = corner {
        block = block.title(corner);
    }
    block
}

// The frame of a popup: the same shape as a panel, its border in the tone of what it holds, and its keys on the bottom edge.
pub fn popup(t: &Theme, title: impl Into<String>, tone_of: Tone, keys: &str) -> Block<'static> {
    Block::bordered()
        .border_type(BorderType::Rounded)
        .padding(Padding::horizontal(PAD_X))
        .border_style(tone(t, tone_of))
        .title(Span::styled(title.into(), strong()))
        .title_bottom(hints(t, keys))
}

// "key meaning · key meaning": each key in color, its meaning dim. Counts and states ("14 rows", "follow") stay dim.
pub fn hints(t: &Theme, text: &str) -> Line<'static> {
    let mut spans = vec![Span::raw(" ")];
    for (i, item) in text.split(DOT).enumerate() {
        if i > 0 {
            spans.push(Span::styled(DOT, muted()));
        }
        match item.split_once(' ') {
            Some((key, rest)) if !key.starts_with(|c: char| c.is_ascii_digit()) => {
                spans.push(Span::styled(key.to_string(), tone(t, Tone::Key)));
                spans.push(Span::styled(format!(" {rest}"), muted()));
            }
            _ => spans.push(Span::styled(item.to_string(), muted())),
        }
    }
    spans.push(Span::raw(" "));
    Line::from(spans)
}

// Rounds the ends of the highlighted row: half-circles in the selection color sit in the padding columns beside the
// list, so the bar reads as a pill like the chips. `row` is the line within `inner`; plain mode has no caps.
pub fn round_selection(
    frame: &mut ratatui::Frame,
    look: &crate::ui::Look,
    inner: Rect,
    row: usize,
) {
    let (left, right) = (look.icons.cap_left, look.icons.cap_right);
    if left.is_empty() || row >= usize::from(inner.height) || inner.x == 0 {
        return;
    }
    let y = inner.y + row as u16;
    let style = Style::new().fg(look.theme.selection.color());
    let buf = frame.buffer_mut();
    buf.set_string(inner.x - 1, y, left, style);
    buf.set_string(inner.x + inner.width, y, right, style);
}

// Dims everything drawn so far, so a popup drawn next is the one thing in focus.
pub fn backdrop(frame: &mut ratatui::Frame) {
    let area = frame.area();
    frame
        .buffer_mut()
        .set_style(area, Style::new().add_modifier(Modifier::DIM));
}

// Empties a popup's area and gives it the theme's own background: clearing alone would show the terminal's
// default color, a different rectangle from the rest of the screen.
pub fn clear(frame: &mut ratatui::Frame, t: &Theme, area: Rect) {
    frame.render_widget(ratatui::widgets::Clear, area);
    if let Some(bg) = t.bg {
        frame
            .buffer_mut()
            .set_style(area, Style::new().bg(bg.color()).fg(t.fg.color()));
    }
}

// A centered popup of at most `max_width` x `max_height` inside `area`.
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

// How a piece of JSON is drawn.
#[derive(Clone, Copy)]
pub enum Syntax {
    Key,
    Str,
    Num,
    Literal,
    Punct,
    Guide,
}

pub fn syntax(t: &Theme, kind: Syntax) -> Style {
    let color = match kind {
        Syntax::Key => t.aqua,
        Syntax::Str => t.green,
        Syntax::Num => t.orange,
        Syntax::Literal => t.purple,
        Syntax::Punct | Syntax::Guide => t.dim,
    };
    Style::new().fg(color.color())
}
