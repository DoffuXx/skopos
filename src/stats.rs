use crate::{
    cost::{dollars, short_count},
    parse::Calls,
    ui::Look,
};
use ratatui::{
    style::{Modifier, Style},
    text::{Line, Span},
};

const TOP_TURNS: usize = 5;

// The body of the `i` overlay: what the session cost and where the money went.
pub fn lines(calls: &Calls, look: &Look) -> Vec<Line<'static>> {
    let t = &look.theme;
    let head = Style::new().fg(t.aqua.color()).add_modifier(Modifier::BOLD);
    let key = Style::new().fg(t.yellow.color());
    let meta = &calls.meta;
    let mut out: Vec<Line<'static>> = Vec::new();

    out.push(Line::styled("Session", head));
    match calls.cost() {
        Some((total, true)) => out.push(Line::from(vec![
            Span::styled("  cost      ", key),
            Span::raw(format!("{} (Claude Code's own total)", dollars(total))),
        ])),
        Some((total, false)) => out.push(Line::from(vec![
            Span::styled("  cost      ", key),
            Span::raw(format!("~{} (estimated from token counts)", dollars(total))),
        ])),
        None => {}
    }
    let u = meta.usage.tokens;
    out.push(Line::from(vec![
        Span::styled("  tokens    ", key),
        Span::raw(format!(
            "{} in · {} out · {} cache write · {} cache read",
            short_count(u.input),
            short_count(u.output),
            short_count(u.cache_write),
            short_count(u.cache_read)
        )),
    ]));
    if calls.agents_cost() > 0.0 {
        out.push(Line::from(vec![
            Span::styled("  subagents ", key),
            Span::raw(format!("~{}", dollars(calls.agents_cost()))),
        ]));
    }

    out.push(Line::raw(""));
    out.push(Line::styled("Models (estimated)", head));
    let mut models: Vec<_> = meta.models.iter().collect();
    models.sort_by(|a, b| b.1.cost.total_cmp(&a.1.cost));
    for (name, usage) in models {
        let more = if usage.unpriced { "+" } else { "" };
        out.push(Line::from(vec![
            Span::styled(format!("  {name:<24}"), key),
            Span::raw(format!(
                "{:>8} tok   ~{}{more}",
                short_count(usage.tokens.total()),
                dollars(usage.cost)
            )),
        ]));
    }

    let turns = calls.costliest_turns(TOP_TURNS);
    if !turns.is_empty() {
        out.push(Line::raw(""));
        out.push(Line::styled("Costliest turns (estimated)", head));
        for i in turns {
            let call = &calls.list[i];
            let summary: String = call.summary.chars().take(60).collect();
            out.push(Line::from(vec![
                Span::styled(format!("  ~{:<8}", dollars(call.usage.cost)), key),
                Span::raw(summary),
            ]));
        }
    }
    out
}
