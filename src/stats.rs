use crate::{cost::short_count, parse::Calls, ui::Look};
use ratatui::{
    style::{Modifier, Style},
    text::{Line, Span},
};

const TOP_TURNS: usize = 5;

// The body of the `i` overlay: what the session used and where the tokens went. Every figure is counted, not priced.
pub fn lines(calls: &Calls, look: &Look) -> Vec<Line<'static>> {
    let t = &look.theme;
    let head = Style::new().fg(t.aqua.color()).add_modifier(Modifier::BOLD);
    let key = Style::new().fg(t.yellow.color());
    let meta = &calls.meta;
    let mut out: Vec<Line<'static>> = Vec::new();

    out.push(Line::styled("Session", head));
    if let Some((total, floor)) = calls.cost() {
        let note = if floor {
            "Claude Code's total at its last snapshot; newer messages are not in it"
        } else {
            "Claude Code's own total"
        };
        out.push(Line::from(vec![
            Span::styled("  cost    ", key),
            Span::raw(format!(
                "{}{} ({note})",
                crate::cost::dollars(total),
                if floor { "+" } else { "" }
            )),
        ]));
    }
    let u = meta.usage.tokens;
    out.push(Line::from(vec![
        Span::styled("  tokens  ", key),
        Span::raw(format!(
            "{} in · {} out · {} cache write · {} cache read",
            short_count(u.input),
            short_count(u.output),
            short_count(u.cache_write),
            short_count(u.cache_read)
        )),
    ]));

    out.push(Line::raw(""));
    out.push(Line::styled("Models", head));
    let mut models: Vec<_> = meta.models.iter().collect();
    models.sort_by_key(|(_, usage)| std::cmp::Reverse(usage.tokens.total()));
    for (name, usage) in models {
        out.push(Line::from(vec![
            Span::styled(format!("  {name:<24}"), key),
            Span::raw(format!("{:>8} tokens", short_count(usage.tokens.total()))),
        ]));
    }

    let turns = calls.heaviest_turns(TOP_TURNS);
    if !turns.is_empty() {
        out.push(Line::raw(""));
        out.push(Line::styled("Heaviest turns", head));
        for i in turns {
            let call = &calls.list[i];
            let summary: String = call.summary.chars().take(60).collect();
            out.push(Line::from(vec![
                Span::styled(
                    format!("  {:<8}", short_count(call.usage.tokens.total())),
                    key,
                ),
                Span::raw(summary),
            ]));
        }
    }
    out
}
