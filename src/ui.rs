use crate::{
    ask::Ask,
    flow,
    highlight::Highlighter,
    icons::Icons,
    mask::scrub,
    md,
    parse::{AgentInfo, Call, Kind, RowInfo, Status},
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
pub fn row(
    call: &Call,
    look: &Look,
    info: &RowInfo,
    note: Option<&str>,
    width: usize,
) -> ListItem<'static> {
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
                if fold.run {
                    // The first call stands for the whole run: `Read ×12`.
                    let total = fold.children + 1;
                    // How many different targets, but only when some repeat; all different says nothing more.
                    let targets = if fold.unique > 0 && fold.unique < total {
                        format!(
                            " · {} {}",
                            fold.unique,
                            target_noun(&call.name, fold.unique)
                        )
                    } else {
                        String::new()
                    };
                    format!("  {arrow} ×{total}{targets}")
                } else {
                    format!(
                        "  {arrow} {} {noun}{}",
                        fold.children,
                        note.map(|n| format!(" · {n}")).unwrap_or_default()
                    )
                },
                fg(look.theme.aqua),
            ),
        );
    }
    ListItem::new(clip(line, width))
}

// Cuts a line to `width` columns and says so with an ellipsis, so a long path reads as shortened, not broken.
pub fn clip(line: Line<'static>, width: usize) -> Line<'static> {
    let total: usize = line.spans.iter().map(Span::width).sum();
    if total <= width || width == 0 {
        return line;
    }
    let room = width - 1;
    let mut out = Vec::new();
    let mut used = 0;
    for span in line.spans {
        let w = span.width();
        if used + w <= room {
            used += w;
            out.push(span);
            continue;
        }
        let mut text = String::new();
        for c in span.content.chars() {
            let cw = unicode_width::UnicodeWidthChar::width(c).unwrap_or(0);
            if used + cw > room {
                break;
            }
            text.push(c);
            used += cw;
        }
        out.push(Span::styled(text, span.style));
        break;
    }
    out.push(Span::styled("…", Style::new().add_modifier(Modifier::DIM)));
    Line::from(out)
}

// What a lookup's targets are called: reads and listings touch files, searches patterns, fetches URLs.
fn target_noun(tool: &str, count: usize) -> &'static str {
    let (one, many) = match tool {
        "Grep" | "Glob" => ("pattern", "patterns"),
        "WebFetch" => ("URL", "URLs"),
        "WebSearch" => ("query", "queries"),
        "LS" => ("folder", "folders"),
        _ => ("file", "files"),
    };
    if count == 1 { one } else { many }
}

// A few words on a call that started a subagent: still working, or what it used. Rows are narrow, so only this.
pub fn agent_note(info: &AgentInfo, look: &Look) -> String {
    let mut parts: Vec<String> = Vec::new();
    if info.running {
        parts.push(format!("{} running", look.icons.background));
    }
    if info.usage.tokens.total() > 0 {
        parts.push(format!(
            "{} tok",
            crate::cost::short_count(info.usage.tokens.total())
        ));
    }
    parts.join(" · ")
}

// The top of a subagent's call: what kind it is, whether it is still working, what it was asked and what it used.
fn agent_header(info: &AgentInfo, look: &Look, width: usize) -> Vec<Line<'static>> {
    let (t, icons) = (&look.theme, &look.icons);
    let kind = if info.kind.is_empty() {
        "agent".to_string()
    } else {
        format!("agent · {}", info.kind)
    };
    let state = if info.running {
        flow::Chip {
            label: format!("{} running", icons.background),
            bg: t.yellow,
        }
    } else {
        flow::Chip {
            label: format!("{} finished", icons.ok),
            bg: t.green,
        }
    };
    let title = flow::Chip {
        label: format!("{}{kind}", icons.flow_link),
        bg: t.aqua,
    };
    let mut lines = flow::chips(&[title, state], width, look);
    if !info.description.is_empty() {
        lines.push(Line::from(info.description.clone()));
    }
    let mut stats = vec![format!(
        "{} call{}",
        info.calls,
        if info.calls == 1 { "" } else { "s" }
    )];
    if info.usage.tokens.total() > 0 {
        stats.push(format!(
            "{} tokens",
            crate::cost::short_count(info.usage.tokens.total())
        ));
    }
    lines.push(Line::from(stats.join(" · ")).dim());
    lines.push(Line::raw(""));
    lines
}

// What the agent was asked, from the call's input.
fn agent_prompt(call: &Call) -> Option<String> {
    let input: serde_json::Value = serde_json::from_str(&call.raw_input).ok()?;
    input["prompt"]
        .as_str()
        .map(scrub)
        .filter(|p| !p.is_empty())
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
            if call.usage.tokens.total() > 0 {
                spans.push(Span::styled(
                    format!("  {}", crate::cost::short_count(call.usage.tokens.total())),
                    fg(t.green),
                ));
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
            // The tool's glyph is the accent color; a call that went wrong tints it like its status mark.
            let glyph = if call.status == Status::Ok && !call.blocked() && !call.interrupted {
                crate::style::tone(t, crate::style::Tone::Accent)
            } else {
                Style::new().fg(color)
            };
            Line::from(vec![
                Span::styled(format!("{icon} "), Style::new().fg(color)),
                Span::styled(format!("{:<6}", call.elapsed_label()), dim),
                Span::styled(marker, dim),
                Span::styled(icons.call(call), glyph),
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
    agent: Option<&AgentInfo>,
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
                format!(
                    "  {} tokens",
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
            Span::styled(
                icons.call(call),
                crate::style::tone(t, crate::style::Tone::Accent),
            ),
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
        crate::style::rule(t, width),
    ];
    if let Some(info) = agent {
        lines.extend(agent_header(info, look, width));
    }
    // An agent call shows its prompt as the text it is; the exact input is still in the raw input below it.
    let prompt = agent.and_then(|_| agent_prompt(call));
    if let Some(prompt) = prompt {
        lines.push(Line::from("── prompt ──").dim());
        lines.extend(md::render(&prompt, width, hl, look));
    } else if call.patch.is_empty() {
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
            if agent.is_some() && !call.output.is_empty() {
                lines.push(Line::from("── result ──").dim());
            }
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
    agent: Option<&AgentInfo>,
) -> Text<'static> {
    let body = detail_text(call, live, hl, look, width, agent);
    if call.kind != Kind::Tool {
        return body;
    }
    let mut lines = meta_lines(call, look);
    lines.push(Line::raw(""));
    // The first two lines are the header and a blank; the metadata above already says the same.
    lines.extend(body.lines.into_iter().skip(2));
    lines.push(Line::raw(""));
    lines.push(Line::from("── raw input ──").dim());
    match serde_json::from_str(&call.raw_input) {
        Ok(value) => lines.extend(crate::json::lines(&value, look, width)),
        Err(_) => {
            if let Some(syntax) = hl.by_extension("json") {
                lines.extend(hl.lines(&call.raw_input, syntax));
            }
        }
    }
    Text::from(lines)
}

fn meta_lines(call: &Call, look: &Look) -> Vec<Line<'static>> {
    let t = &look.theme;
    let mut rows: Vec<(&str, String, Style)> = Vec::new();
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
    if matches!(call.input_lang, "" | "json")
        && let Ok(value) = serde_json::from_str(&call.input)
    {
        return crate::json::lines(&value, look, width);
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
        let text: String = view_text(&calls.list[0], None, &hl, &look, 80, None)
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

    #[test]
    fn a_long_line_is_cut_with_an_ellipsis_at_the_width() {
        let line = Line::from(vec![Span::raw("ab "), Span::raw("cdefghijkl")]);
        let cut = clip(line.clone(), 8);
        let text: String = cut.spans.iter().map(|s| s.content.as_ref()).collect();
        assert_eq!(text, "ab cdef…");
        assert_eq!(clip(line, 13).spans.len(), 2);
    }

    #[test]
    fn a_run_of_reads_says_how_many_files_when_some_repeat() {
        let mut calls = crate::parse::Calls::default();
        for (n, file) in ["a", "b", "a", "b", "a", "b"].iter().enumerate() {
            calls.feed(&format!(
                r#"{{"type":"assistant","uuid":"u{n}","message":{{"content":[{{"type":"tool_use","id":"t{n}","name":"Read","input":{{"file_path":"/{file}.rs"}}}}]}}}}"#
            ));
            calls.feed(&format!(
                r#"{{"type":"user","uuid":"r{n}","message":{{"content":[{{"type":"tool_result","tool_use_id":"t{n}","content":"x"}}]}}}}"#
            ));
        }
        let look = Look {
            icons: Icons::plain(),
            theme: Theme::default(),
            flow: true,
        };
        let rows = calls.rows(&Default::default());
        assert_eq!(rows.len(), 1);
        let info = rows[0];
        let fold = info.fold.unwrap();
        assert_eq!((fold.children, fold.unique), (5, 2));
        let item = format!("{:?}", row(&calls.list[0], &look, &info, None, 80));
        assert!(item.contains("×6 · 2 files"), "{item}");
    }

    #[test]
    fn an_agent_call_shows_its_kind_state_prompt_and_result() {
        use crate::parse::AgentMeta;
        let mut calls = crate::parse::Calls::default();
        calls.feed(r#"{"type":"assistant","uuid":"a","timestamp":"2026-12-12T10:00:00.000Z","message":{"content":[{"type":"tool_use","id":"t1","name":"Agent","input":{"description":"Scan docs","prompt":"Check the **docs** for stale examples."}}]}}"#);
        calls.feed(r#"{"type":"user","uuid":"b","toolUseResult":{"agentId":"ag"},"message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"Found **two** stale examples."}]}}"#);
        calls.register_agent(
            "ag",
            AgentMeta {
                kind: "general-purpose".into(),
                description: "Scan docs for stale examples".into(),
                finished: Some(true),
                ..Default::default()
            },
        );
        let look = Look {
            icons: Icons::plain(),
            theme: Theme::default(),
            flow: true,
        };
        let hl = Highlighter::new(&look.theme);
        let infos = calls.agent_infos();
        let text: String = detail_text(&calls.list[0], None, &hl, &look, 80, infos.get(&0))
            .lines
            .iter()
            .map(|l| {
                l.spans
                    .iter()
                    .map(|s| s.content.as_ref())
                    .collect::<String>()
                    + "\n"
            })
            .collect();
        for expected in [
            "agent · general-purpose",
            "✓ finished",
            "Scan docs for stale examples",
            "── prompt ──",
            "Check the docs for stale examples.",
            "── result ──",
            "Found two stale examples.",
        ] {
            assert!(text.contains(expected), "missing {expected:?} in:\n{text}");
        }
        // A call that started no agent is unchanged.
        let plain = detail_text(&calls.list[0], None, &hl, &look, 80, None);
        assert!(
            !plain
                .lines
                .iter()
                .any(|l| l.spans.iter().any(|s| s.content.contains("── prompt ──")))
        );
    }
}
