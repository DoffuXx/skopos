use crate::{
    cost::dollars,
    parse::{Calls, Kind, Status},
    ui::Look,
};
use chrono::Utc;
use ratatui::{
    style::{Modifier, Style},
    text::{Line, Span},
};

const SPINNER: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
// A call still without a result in a session that went quiet is a leftover, not live work.
const LIVE_SECS: i64 = 15 * 60;

// The strip above the panes: cost, prompt cache and model on the left, live work on the right.
// Whatever does not fit the width is dropped, least important last.
pub fn line(calls: &Calls, look: &Look, width: usize, tick: usize) -> Line<'static> {
    let (t, icons) = (&look.theme, &look.icons);
    let meta = &calls.meta;
    let sep = Span::styled("  │  ", Style::new().fg(t.dim.color()));
    let mut left: Vec<Vec<Span<'static>>> = Vec::new();

    if let Some((total, floor)) = calls.cost() {
        let more = if floor { "+" } else { "" };
        left.push(vec![Span::styled(
            format!("{}{}{more}", icons.cost, dollars(total)),
            Style::new()
                .fg(t.green.color())
                .add_modifier(Modifier::BOLD),
        )]);
    }
    if let Some(span) = cache(calls, look) {
        left.push(vec![span]);
    }
    if let Some(model) = &meta.model {
        left.push(vec![Span::styled(
            format!("{}{model}", icons.model),
            Style::new().fg(t.aqua.color()),
        )]);
    }

    let right = now(calls, look, tick);
    let right_width = right.as_ref().map_or(0, |s| s.width() + 2);
    let mut spans: Vec<Span<'static>> = vec![Span::raw(" ")];
    let mut used = 1;
    for part in left {
        let w: usize = part.iter().map(|s| s.width()).sum::<usize>() + sep.width();
        if used + w + right_width > width {
            break;
        }
        if used > 1 {
            spans.push(sep.clone());
        }
        spans.extend(part);
        used = spans.iter().map(|s| s.width()).sum();
    }
    if let Some(right) = right
        && used + right.width() < width
    {
        spans.push(Span::raw(" ".repeat(width - used - right.width() - 1)));
        spans.push(right);
    }
    Line::from(spans)
}

// The row of open chats; the shown one is highlighted. Also returns each tab's column range, for clicks.
pub fn tabs(
    names: &[&str],
    active: Option<usize>,
    look: &Look,
    x: u16,
) -> (Line<'static>, Vec<(u16, u16)>) {
    let t = &look.theme;
    let mut spans = Vec::new();
    let mut cells = Vec::new();
    let mut at = x;
    for (i, name) in names.iter().enumerate() {
        let text = format!(" {} {name} ", i + 1);
        let width = text.chars().count() as u16;
        let style = if Some(i) == active {
            Style::new()
                .bg(t.selection.color())
                .add_modifier(Modifier::BOLD)
        } else {
            Style::new().add_modifier(Modifier::DIM)
        };
        spans.push(Span::styled(text, style));
        spans.push(Span::raw(" "));
        cells.push((at, at + width));
        at += width + 1;
    }
    (Line::from(spans), cells)
}

// How long the prompt cache keeps the conversation cheap; a cold cache means the next message pays full price.
fn cache(calls: &Calls, look: &Look) -> Option<Span<'static>> {
    let meta = &calls.meta;
    let age = (Utc::now() - meta.last_at?).num_seconds();
    let ttl = if meta.cache_ttl > 0 {
        meta.cache_ttl
    } else {
        3600
    } as i64;
    let t = &look.theme;
    let left = ttl - age;
    let (text, color) = match left {
        l if l <= 0 => ("cold".to_string(), t.red),
        l if l < 300 => (format!("{}m", l / 60 + 1), t.yellow),
        l => (format!("{}m", l / 60), t.dim),
    };
    Some(Span::styled(
        format!("{}{text}", look.icons.cache),
        Style::new().fg(color.color()),
    ))
}

// The call being worked on right now, with a spinner and how long it has run.
fn now(calls: &Calls, look: &Look, tick: usize) -> Option<Span<'static>> {
    let recent = calls
        .meta
        .last_at
        .is_some_and(|at| (Utc::now() - at).num_seconds() < LIVE_SECS);
    let call = calls
        .list
        .iter()
        .rev()
        .find(|c| c.kind == Kind::Tool && c.status == Status::Running)
        .filter(|_| recent)?;
    Some(Span::styled(
        format!(
            "{} {} {}",
            SPINNER[tick % SPINNER.len()],
            call.display_name(),
            call.elapsed_label()
        ),
        Style::new().fg(look.theme.aqua.color()),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(line: &Line) -> String {
        line.spans.iter().map(|s| s.content.as_ref()).collect()
    }

    #[test]
    fn shows_cost_and_cache_and_drops_the_tail_when_narrow() {
        let mut calls = Calls::default();
        let now = Utc::now().to_rfc3339();
        calls.feed(&format!(
            r#"{{"type":"assistant","uuid":"a","timestamp":"{now}","message":{{"id":"m","model":"claude-sonnet-5-5","usage":{{"input_tokens":1000000,"output_tokens":0,"cache_creation_input_tokens":10,"cache_creation":{{"ephemeral_1h_input_tokens":10}}}},"content":[{{"type":"text","text":"hi"}}]}}}}"#
        ));
        calls.feed(r#"{"type":"cost-state","totalCostUSD":2.0}"#);
        let look = Look {
            icons: crate::icons::Icons::plain(),
            theme: crate::theme::Theme::default(),
            flow: true,
        };
        let wide = text(&line(&calls, &look, 120, 0));
        assert!(wide.contains("$2.00") && !wide.contains("~"), "{wide}");
        assert!(wide.contains("cache"), "{wide}");
        assert!(wide.contains("claude-sonnet-5-5"), "{wide}");
        let (strip, cells) = tabs(&["a", "bb"], Some(1), &look, 0);
        assert_eq!(text(&strip), " 1 a   2 bb  ");
        assert_eq!(cells, vec![(0, 5), (6, 12)]);
        let narrow = text(&line(&calls, &look, 30, 0));
        assert!(
            narrow.contains("$2.00") && !narrow.contains("claude-sonnet"),
            "{narrow}"
        );
    }
}
