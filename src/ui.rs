use crate::{
    ask::Ask,
    flow,
    highlight::Highlighter,
    icons::Icons,
    mask::scrub,
    md,
    parse::{Call, Kind, RowInfo, Status},
    pipeline,
    shape::{self, MAX_LINES},
    tail::LiveOutput,
    theme::Theme,
};
use ratatui::{
    style::{Color, Modifier, Style, Stylize},
    text::{Line, Span, Text},
    widgets::ListItem,
};

pub struct Look {
    pub icons: Icons,
    pub theme: Theme,
    // The pipeline flow view (rail and step chips); off shows the plain command and cleaned log.
    pub flow: bool,
}

fn fg(color: crate::theme::Rgb) -> Style {
    Style::new().fg(color.color())
}

fn bold(color: crate::theme::Rgb) -> Style {
    fg(color).add_modifier(Modifier::BOLD)
}

fn status_style(status: Status, look: &Look) -> (&'static str, Color) {
    let (icons, t) = (&look.icons, &look.theme);
    match status {
        Status::Running => (icons.running, t.yellow.color()),
        Status::Ok => (icons.ok, t.green.color()),
        Status::Error => (icons.error, t.red.color()),
    }
}

// One row of the list: the call's own line, indented under its parent if a subagent made it, and a fold marker
// on a call that started one.
pub fn row(call: &Call, look: &Look, info: &RowInfo) -> ListItem<'static> {
    let mut line = row_line(call, look);
    if info.depth > 0 {
        let branch = if info.last { "  ╰─" } else { "  ├─" };
        let dim = Style::new().add_modifier(Modifier::DIM);
        line.spans.insert(0, Span::styled(branch, dim));
    }
    if let Some(fold) = info.fold {
        let arrow = if fold.collapsed { "▸" } else { "▾" };
        let noun = if fold.children == 1 { "call" } else { "calls" };
        // Before the summary, which is what gets clipped on a narrow pane.
        let at = line.spans.len().saturating_sub(1);
        line.spans.insert(
            at,
            Span::styled(
                format!("  {arrow} {} {noun}", fold.children),
                fg(look.theme.aqua),
            ),
        );
    }
    ListItem::new(line)
}

fn row_line(call: &Call, look: &Look) -> Line<'static> {
    let (icons, t) = (&look.icons, &look.theme);
    let dim = Style::new().add_modifier(Modifier::DIM);
    match call.kind {
        Kind::Narration => Line::from(vec![
            Span::styled(format!("  {} ", icons.narration), dim),
            Span::styled(call.summary.clone(), dim),
        ]),
        Kind::Prompt => {
            let mut spans = vec![
                Span::styled(format!("{} ", icons.prompt), bold(t.yellow)),
                Span::styled("you", bold(t.yellow)),
            ];
            // A turn still in progress has no duration yet; leaving a blank slot would open a gap.
            let turn = call.elapsed_label();
            if !turn.is_empty() {
                spans.push(Span::styled(format!("  {turn}"), dim));
            }
            spans.push(Span::styled(
                format!("  {}", call.summary),
                Style::new().bold(),
            ));
            Line::from(spans)
        }
        Kind::Tool => {
            let (icon, color) = status_style(call.status, look);
            // Background commands return instantly, so a check mark would lie about them.
            let (icon, color) = if call.live_path.is_some() {
                (icons.background, t.aqua.color())
            } else {
                (icon, color)
            };
            let (icon, color) = if call.blocked() {
                (icons.blocked, t.red.color())
            } else if call.interrupted {
                (icons.interrupted, t.orange.color())
            } else {
                (icon, color)
            };
            // Time hugs the icon (left-aligned, fixed width) so names still line up without a gap before it.
            // The summary is last because it gets clipped.
            let marker = if call.sidechain { "↳" } else { " " };
            // Edits and writes show their size in the list, so changes can be scanned without opening them.
            let (added, removed) = call.diff_stats();
            let (added, removed) = if call.patch.is_empty() {
                (String::new(), String::new())
            } else {
                (format!("  +{added}"), format!(" -{removed}"))
            };
            Line::from(vec![
                Span::styled(format!("{icon} "), Style::new().fg(color)),
                Span::styled(format!("{:<6}", call.elapsed_label()), dim),
                Span::styled(marker, dim),
                Span::raw(icons.tool(&call.name)),
                Span::styled(
                    call.display_name().to_string(),
                    Style::new().add_modifier(Modifier::BOLD),
                ),
                Span::styled(added, fg(t.green)),
                Span::styled(removed, fg(t.red)),
                Span::raw(format!("  {}", call.summary)),
            ])
        }
    }
}

pub fn detail_text(
    call: &Call,
    live: Option<LiveOutput>,
    hl: &Highlighter,
    look: &Look,
    width: usize,
) -> Text<'static> {
    let (icons, t) = (&look.icons, &look.theme);
    if call.kind != Kind::Tool {
        let header = if call.kind == Kind::Prompt {
            let turn = call.elapsed_label();
            let turn = if turn.is_empty() {
                turn
            } else {
                format!("  turn took {turn}")
            };
            let spent = call.usage;
            let used = if spent.tokens.total() == 0 {
                String::new()
            } else {
                let cost = if spent.cost > 0.0 {
                    format!(" · ~{}", crate::cost::dollars(spent.cost))
                } else {
                    String::new()
                };
                format!(
                    "  {} tokens{cost}",
                    crate::cost::short_count(spent.tokens.total())
                )
            };
            Line::from(vec![
                Span::styled(format!("{} you", icons.prompt), bold(t.yellow)),
                Span::raw(turn).dim(),
                Span::raw(used).dim(),
            ])
        } else {
            Line::from(format!("{} claude", icons.narration)).dim()
        };
        let mut lines = vec![header, Line::raw("")];
        lines.extend(md::render(&call.output, width, hl, look));
        return Text::from(lines);
    }
    let (icon, color) = status_style(call.status, look);
    let (permission, permission_style) = match &call.decision {
        Some(d) if !d.accepted => (
            format!("  {} blocked ({})", icons.blocked, d.by),
            bold(t.red),
        ),
        Some(d) => (format!("  accepted ({})", d.by), Style::new().dim()),
        None => (String::new(), Style::new()),
    };
    let mut lines = vec![
        Line::from(vec![
            Span::styled(format!("{icon} "), Style::new().fg(color)),
            Span::raw(icons.tool(&call.name)),
            Span::styled(
                call.display_name().to_string(),
                Style::new().add_modifier(Modifier::BOLD),
            ),
            Span::raw(format!("  {}", call.elapsed_label())).dim(),
            Span::raw(if call.sidechain { "  ↳ subagent" } else { "" }).dim(),
            Span::styled(permission, permission_style),
            Span::styled(
                if call.interrupted {
                    format!("  {} interrupted", icons.interrupted)
                } else {
                    String::new()
                },
                fg(t.orange),
            ),
            Span::styled(
                if live.is_some() {
                    format!("  {} background", icons.background)
                } else {
                    String::new()
                },
                fg(t.aqua),
            ),
        ]),
        Line::raw(""),
    ];
    if call.patch.is_empty() {
        lines.extend(input_lines(call, hl, look, width));
    } else {
        lines.extend(shape::diff_lines(call, hl, look, width));
    }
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
            let hidden = output.lines().count().saturating_sub(MAX_LINES);
            if hidden > 0 {
                lines.push(Line::from(format!("… {hidden} earlier lines hidden")).dim());
            }
            lines.extend(
                output
                    .lines()
                    .skip(hidden)
                    .map(|l| Line::raw(l.to_string())),
            );
        }
        None => {
            lines.extend(shape::output_lines(call, hl, look, width));
            if !call.stderr.is_empty() {
                lines.push(Line::raw(""));
                lines.push(Line::from("── stderr ──").dim());
                lines.extend(
                    call.stderr
                        .lines()
                        .map(|l| Line::styled(l.to_string(), fg(t.red))),
                );
            }
        }
    }
    Text::from(lines)
}

// The Ask section appended under the details view: the question, then the answer as Markdown.
pub fn ask_lines(ask: &Ask, width: usize, hl: &Highlighter, look: &Look) -> Vec<Line<'static>> {
    let (question, body) = match ask {
        Ask::Pending { question } => (question, vec![Line::from("asking Claude…").dim()]),
        Ask::Done { question, answer } => (question, md::render(answer, width, hl, look)),
        Ask::Failed { question, error } => (
            question,
            vec![Line::styled(
                format!("could not ask: {error}"),
                fg(look.theme.red),
            )],
        ),
    };
    let mut lines = vec![
        Line::raw(""),
        Line::from("── ask claude ──").dim(),
        Line::styled(format!("› {question}"), bold(look.theme.yellow)),
        Line::raw(""),
    ];
    lines.extend(body);
    lines
}

// The Enter view: everything the side pane shows, plus metadata and the raw tool input.
pub fn view_text(
    call: &Call,
    live: Option<LiveOutput>,
    hl: &Highlighter,
    look: &Look,
    width: usize,
) -> Text<'static> {
    let body = detail_text(call, live, hl, look, width);
    if call.kind != Kind::Tool {
        return body;
    }
    let mut lines = meta_lines(call, look);
    lines.push(Line::raw(""));
    // The first two lines are the header and a blank; the metadata above already says the same.
    lines.extend(body.lines.into_iter().skip(2));
    if let Some(syntax) = hl.by_extension("json") {
        lines.push(Line::raw(""));
        lines.push(Line::from("── raw input ──").dim());
        lines.extend(hl.lines(&call.raw_input, syntax));
    }
    Text::from(lines)
}

fn meta_lines(call: &Call, look: &Look) -> Vec<Line<'static>> {
    let t = &look.theme;
    let mut rows: Vec<(&str, String, Style)> = Vec::new();
    rows.push(("Tool", call.display_name().to_string(), Style::new().bold()));
    if let Some(server) = call.server() {
        rows.push(("MCP server", server.to_string(), Style::new()));
    }
    let (status, color) = match call.status {
        Status::Running => ("running", t.yellow),
        Status::Ok => ("ok", t.green),
        Status::Error => ("error", t.red),
    };
    rows.push(("Status", status.to_string(), fg(color)));
    for (label, value) in [
        ("Duration", call.elapsed_label()),
        ("Started", call.started_label()),
        ("Finished", call.finished_label()),
    ] {
        if !value.is_empty() {
            rows.push((label, value, Style::new()));
        }
    }
    match &call.decision {
        Some(d) if !d.accepted => {
            rows.push(("Permission", format!("blocked ({})", d.by), bold(t.red)))
        }
        Some(d) => rows.push(("Permission", format!("accepted ({})", d.by), Style::new())),
        None => {}
    }
    if call.interrupted {
        rows.push(("Interrupted", "yes".into(), fg(t.orange)));
    }
    if call.sidechain {
        rows.push(("Subagent", "yes".into(), Style::new()));
    }
    if !call.id.is_empty() {
        rows.push(("Tool ID", call.id.clone(), Style::new()));
    }
    if let Some(path) = &call.live_path {
        rows.push(("Background", path.display().to_string(), Style::new()));
    }
    rows.push((
        "Output",
        format!(
            "{} · {} bytes",
            count(call.output.lines().count(), "line"),
            call.output.len()
        ),
        Style::new(),
    ));
    if !call.stderr.is_empty() {
        rows.push((
            "Stderr",
            count(call.stderr.lines().count(), "line"),
            fg(t.red),
        ));
    }
    rows.into_iter()
        .map(|(label, value, style)| {
            Line::from(vec![
                Span::styled(format!("{label:<12}"), Style::new().dim()),
                Span::styled(value, style),
            ])
        })
        .collect()
}

fn count(n: usize, noun: &str) -> String {
    format!("{n} {noun}{}", if n == 1 { "" } else { "s" })
}

fn input_lines(call: &Call, hl: &Highlighter, look: &Look, width: usize) -> Vec<Line<'static>> {
    let prompt_style = fg(look.theme.aqua);
    let is_shell = call.input_lang == "sh";
    // A pipeline or && chain is drawn as a flow; the raw input below still shows the command as sent.
    if is_shell
        && look.flow
        && let Some(pieces) = pipeline::flow(&call.input, width.saturating_sub(2))
    {
        return flow::rail(&pieces, call, hl, look);
    }
    let lang = if call.input_lang.is_empty() {
        "json"
    } else {
        call.input_lang
    };
    let Some(syntax) = hl.by_extension(lang) else {
        return call
            .input
            .lines()
            .map(|l| Line::styled(format!("$ {l}"), prompt_style))
            .collect();
    };
    let mut lines = hl.lines(&call.input, syntax);
    if is_shell {
        for (i, line) in lines.iter_mut().enumerate() {
            let prompt = if i == 0 { "$ " } else { "  " };
            line.spans.insert(0, Span::styled(prompt, prompt_style));
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn details_view_adds_metadata_and_raw_input() {
        let mut calls = crate::parse::Calls::default();
        calls.feed(r#"{"type":"assistant","timestamp":"2026-12-13T10:00:00.000Z","message":{"content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"ls","description":"list"}}]}}"#);
        calls.feed(r#"{"type":"user","timestamp":"2026-12-13T10:00:02.000Z","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"a\nb"}]}}"#);
        let look = Look {
            icons: Icons::plain(),
            theme: Theme::default(),
            flow: true,
        };
        let hl = Highlighter::new(&look.theme);
        let text: String = view_text(&calls.list[0], None, &hl, &look, 80)
            .lines
            .iter()
            .map(|l| {
                l.spans
                    .iter()
                    .map(|s| s.content.as_ref())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n");
        for needle in [
            "Tool ID",
            "t1",
            "2 lines",
            "raw input",
            "\"description\": \"list\"",
        ] {
            assert!(text.contains(needle), "missing {needle:?} in:\n{text}");
        }
    }
}
