use crate::{
    cost::dollars,
    parse::{Calls, Kind, Status},
    style::{self, DOT, Tone},
    ui::Look,
};
use chrono::Utc;
use ratatui::text::{Line, Span};

const SPINNER: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
// A call still without a result in a session that went quiet is a leftover, not live work.
const LIVE_SECS: i64 = 15 * 60;
// The cache is worth a mention only when it is about to expire.
const CACHE_WARN_SECS: i64 = 300;

// What the session is doing, on the border of the top-right panel: the running call, Claude Code's cost, the model,
// and the prompt cache only when it is about to run out. Right-aligned; None when there is nothing to say.
pub fn corner(calls: &Calls, look: &Look, tick: usize) -> Option<Line<'static>> {
    let t = &look.theme;
    let mut parts: Vec<Span<'static>> = Vec::new();
    if let Some(live) = now(calls, look, tick) {
        parts.push(live);
    }
    if let Some((total, floor)) = calls.cost() {
        let more = if floor { "+" } else { "" };
        parts.push(Span::styled(
            format!("{}{}{more}", look.icons.cost, dollars(total)),
            style::tone(t, Tone::Ok),
        ));
    }
    if let Some(model) = &calls.meta.model {
        let short = model.strip_prefix("claude-").unwrap_or(model);
        parts.push(Span::styled(
            format!("{}{short}", look.icons.model),
            style::muted(),
        ));
    }
    if let Some(cache) = expiring_cache(calls, look) {
        parts.push(cache);
    }
    if parts.is_empty() {
        return None;
    }
    let mut spans = vec![Span::raw(" ")];
    for (i, part) in parts.into_iter().enumerate() {
        if i > 0 {
            spans.push(Span::styled(DOT, style::muted()));
        }
        spans.push(part);
    }
    spans.push(Span::raw(" "));
    Some(Line::from(spans).right_aligned())
}

// Time left on the prompt cache while it is short. The lifetime (5 minutes or 1 hour) is known only once the
// transcript has shown a cache write, so nothing is guessed before that.
fn expiring_cache(calls: &Calls, look: &Look) -> Option<Span<'static>> {
    let meta = &calls.meta;
    let ttl = i64::try_from(meta.cache_ttl).ok().filter(|&t| t > 0)?;
    let left = ttl - (Utc::now() - meta.last_at?).num_seconds();
    if left <= 0 || left >= CACHE_WARN_SECS {
        return None;
    }
    Some(Span::styled(
        format!("{}{}m", look.icons.cache, (left + 59) / 60),
        style::tone(&look.theme, Tone::Warn),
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
        style::tone(&look.theme, Tone::Accent),
    ))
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
            style::selected(t)
        } else {
            style::muted()
        };
        spans.push(Span::styled(text, style));
        spans.push(Span::raw(" "));
        cells.push((at, at + width));
        at += width + 1;
    }
    (Line::from(spans), cells)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(line: &Line) -> String {
        line.spans.iter().map(|s| s.content.as_ref()).collect()
    }

    fn look() -> Look {
        Look {
            icons: crate::icons::Icons::plain(),
            theme: crate::theme::Theme::default(),
            flow: true,
        }
    }

    fn calls_with(last_at: chrono::DateTime<Utc>, extra: &str) -> Calls {
        let mut calls = Calls::default();
        calls.feed(&format!(
            r#"{{"type":"assistant","uuid":"a","timestamp":"{}","message":{{"id":"m","model":"claude-sonnet-5-5","usage":{{"input_tokens":10,"output_tokens":0,"cache_creation_input_tokens":10,"cache_creation":{{"ephemeral_1h_input_tokens":10}}}},"content":[{{"type":"text","text":"hi"}}]{extra}}}}}"#,
            last_at.to_rfc3339()
        ));
        calls.feed(r#"{"type":"cost-state","totalCostUSD":2.0}"#);
        calls
    }

    #[test]
    fn the_corner_says_cost_and_model_and_nothing_else_for_an_old_idle_chat() {
        let old = Utc::now() - chrono::Duration::days(3);
        let line = corner(&calls_with(old, ""), &look(), 0).unwrap();
        assert_eq!(text(&line), " $2.00 · sonnet-5-5 ");
        assert!(corner(&Calls::default(), &look(), 0).is_none());
    }

    #[test]
    fn the_cache_is_mentioned_only_while_it_is_about_to_expire() {
        // A 1-hour cache written 58 minutes ago has about 2 minutes left.
        let soon = Utc::now() - chrono::Duration::minutes(58);
        let line = corner(&calls_with(soon, ""), &look(), 0).unwrap();
        assert!(text(&line).contains("cache 2m"), "{}", text(&line));
        let fresh = Utc::now() - chrono::Duration::minutes(5);
        assert!(!text(&corner(&calls_with(fresh, ""), &look(), 0).unwrap()).contains("cache"));
    }

    #[test]
    fn tabs_are_numbered_and_report_their_columns() {
        let (strip, cells) = tabs(&["a", "bb"], Some(1), &look(), 0);
        assert_eq!(text(&strip), " 1 a   2 bb  ");
        assert_eq!(cells, vec![(0, 5), (6, 12)]);
    }
}
