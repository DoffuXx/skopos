use crate::{
    flow,
    highlight::Highlighter,
    md::{self, Align},
    parse::Call,
    pipeline::{self, Ci, CiLog},
    theme::Rgb,
    ui::Look,
};
use ratatui::{
    style::{Modifier, Style},
    text::{Line, Span},
};
use regex::Regex;
use serde_json::Value;
use std::sync::OnceLock;
use unicode_width::UnicodeWidthStr;

// Output is capped so one huge result cannot stall rendering.
pub const MAX_LINES: usize = 2000;
const MAX_JSON_BYTES: usize = 400_000;
const MAX_TABLE_ROWS: usize = 200;
const MAX_TABLE_COLUMNS: usize = 12;
const MAX_CELL_CHARS: usize = 60;

fn fg(color: Rgb) -> Style {
    Style::new().fg(color.color())
}

// What a result looks like decides how it is drawn: diffs, tables, Markdown, JSON, code, or colored log lines.
pub fn output_lines(
    call: &Call,
    hl: &Highlighter,
    look: &Look,
    width: usize,
) -> Vec<Line<'static>> {
    let mut lines: Vec<Line<'static>> = call
        .images
        .iter()
        .map(|image| Line::styled(format!("{} {image}", look.icons.image), fg(look.theme.aqua)))
        .collect();
    let text = call.output.as_str();
    if !call.patch.is_empty() {
        // The diff above already shows the change; the result text is only "file updated".
        lines.extend(
            text.lines()
                .map(|l| Line::styled(l.to_string(), Style::new().add_modifier(Modifier::DIM))),
        );
        return lines;
    }
    if text.is_empty() {
        return lines;
    }
    let total = text.lines().count();
    // A log's verdict is at its end, so only a file read keeps just the start; anything else keeps both ends.
    let both_ends = total > MAX_LINES && call.name != "Read";
    // Work on the capped text for anything that is not whole-document (JSON), so a huge log costs little.
    let head = if both_ends {
        head_and_tail(text, total)
    } else {
        text.lines().take(MAX_LINES).collect::<Vec<_>>().join("\n")
    };
    let mut body = shaped(call, text, &head, hl, look, width);
    let hidden = if both_ends {
        0
    } else if body.len() > MAX_LINES {
        let extra = body.len() - MAX_LINES;
        body.truncate(MAX_LINES);
        extra
    } else {
        total.saturating_sub(MAX_LINES)
    };
    lines.extend(body);
    if hidden > 0 {
        lines.push(Line::styled(
            format!("… {hidden} more lines"),
            Style::new().add_modifier(Modifier::DIM),
        ));
    }
    lines
}

const HEAD_LINES: usize = 400;

// The first HEAD_LINES and the rest of the budget from the end, with one marker line for the gap.
fn head_and_tail(text: &str, total: usize) -> String {
    let tail = MAX_LINES - HEAD_LINES;
    let lines: Vec<&str> = text.lines().collect();
    let gap = format!("… {} lines hidden …", total - HEAD_LINES - tail);
    let mut kept: Vec<&str> = lines[..HEAD_LINES].to_vec();
    kept.push(&gap);
    kept.extend(&lines[total - tail..]);
    kept.join("\n")
}

fn shaped(
    call: &Call,
    full: &str,
    head: &str,
    hl: &Highlighter,
    look: &Look,
    width: usize,
) -> Vec<Line<'static>> {
    if call.name == "Read" {
        return read_lines(call, head, hl);
    }
    // A subagent hands back prose, usually Markdown.
    if matches!(call.name.as_str(), "Agent" | "Task") {
        return md::render(head, width, hl, look);
    }
    // MCP tools (browser, database, ...) answer in Markdown, with fenced JSON and headings.
    if call.name.starts_with("mcp__") && looks_markdown(head) {
        return md::render(head, width, hl, look);
    }
    if let Some(lines) = json_lines(full, hl, look, width) {
        return lines;
    }
    if call.name == "Bash" {
        if let Some(log) = pipeline::ci_log(head) {
            return ci_lines(log, look, width);
        }
        if let Some(lines) = column_lines(full, look, width) {
            return lines;
        }
    }
    if let Some(syntax) = hl.detect(head) {
        return hl.lines(head, syntax);
    }
    head.lines().map(|l| colorize(l, look)).collect()
}

// ps, docker ps and kubectl output: a header over aligned columns, drawn as a table like database rows.
fn column_lines(text: &str, look: &Look, width: usize) -> Option<Vec<Line<'static>>> {
    let table = pipeline::column_table(text, MAX_TABLE_ROWS, MAX_TABLE_COLUMNS)?;
    let aligns: Vec<Align> = table
        .right
        .iter()
        .map(|&right| if right { Align::Right } else { Align::Left })
        .collect();
    let grid = table
        .grid
        .into_iter()
        .map(|row| row.iter().map(|c| truncate_cell(c)).collect())
        .collect();
    let mut lines = md::grid_table(grid, &aligns, width, look);
    if table.more > 0 {
        lines.push(Line::styled(
            format!("… {} more rows", table.more),
            Style::new().add_modifier(Modifier::DIM),
        ));
    }
    Some(lines)
}

// CI logs without their timestamps: a strip of steps on top, then each step's lines with groups indented
// and failures marked.
fn ci_lines(log: CiLog, look: &Look, width: usize) -> Vec<Line<'static>> {
    let t = &look.theme;
    let mut lines = if look.flow {
        flow::ci_strip(&log, look, width)
    } else {
        Vec::new()
    };
    // The strip already names the job, so the dividers below it only need the step.
    let job = if look.flow {
        flow::shared_job(&log)
    } else {
        None
    };
    lines.extend(log.items.into_iter().map(|item| match item {
        Ci::Step(name) => Line::styled(
            format!("── {} ──", flow::without_job(&name, job.as_deref())),
            Style::new().add_modifier(Modifier::DIM),
        ),
        Ci::Group(name) => Line::styled(
            format!("▸ {name}"),
            Style::new().add_modifier(Modifier::BOLD),
        ),
        Ci::Command(text) => Line::styled(format!("$ {text}"), fg(t.aqua)),
        // The ✗ is also what error-jump (e / E) stops on, since "exit code 1" alone has no error word.
        Ci::Error(text) => {
            Line::styled(format!("✗ {text}"), fg(t.red).add_modifier(Modifier::BOLD))
        }
        Ci::Warning(text) => Line::styled(format!("⚠ {text}"), fg(t.yellow)),
        Ci::Plain { text, indented } => {
            let mut line = colorize(&text, look);
            if indented {
                line.spans.insert(0, Span::raw("  "));
            }
            line
        }
    }));
    lines
}

fn looks_markdown(text: &str) -> bool {
    text.contains("```")
        || text
            .lines()
            .any(|l| l.starts_with("# ") || l.starts_with("## ") || l.starts_with("### "))
        || text.contains("\n|--")
        || text.contains("\n| --")
}

// Read prefixes every line with its number; highlight the code alone and keep the numbers dim.
fn read_lines(call: &Call, text: &str, hl: &Highlighter) -> Vec<Line<'static>> {
    let (gutters, code): (Vec<&str>, Vec<&str>) = text.lines().map(split_gutter).unzip();
    let mut lines = match call.ext.as_deref().and_then(|e| hl.by_extension(e)) {
        Some(syntax) => hl.lines(&(code.join("\n") + "\n"), syntax),
        None => code.iter().map(|c| Line::raw(c.to_string())).collect(),
    };
    for (line, gutter) in lines.iter_mut().zip(align_gutters(&gutters)) {
        line.spans.insert(
            0,
            Span::styled(gutter, Style::new().add_modifier(Modifier::DIM)),
        );
    }
    lines
}

// Claude Code does not pad the numbers ("9 " then "10 "), so without this the code shifts at line 10.
fn align_gutters(gutters: &[&str]) -> Vec<String> {
    let width = gutters.iter().map(|g| g.trim().len()).max().unwrap_or(0);
    gutters
        .iter()
        .map(|g| match g.trim() {
            "" => String::new(),
            number => format!("{number:>width$} │ "),
        })
        .collect()
}

// "  12 code" -> ("  12 ", "code"). Tabs were already turned into spaces by scrub.
fn split_gutter(line: &str) -> (&str, &str) {
    let trimmed = line.trim_start();
    let digits = trimmed.chars().take_while(char::is_ascii_digit).count();
    if digits > 0 && trimmed[digits..].starts_with(' ') {
        line.split_at(line.len() - trimmed.len() + digits + 1)
    } else {
        ("", line)
    }
}

// ---- JSON ----

fn json_lines(
    text: &str,
    hl: &Highlighter,
    look: &Look,
    width: usize,
) -> Option<Vec<Line<'static>>> {
    let trimmed = text.trim();
    if !matches!(trimmed.chars().next(), Some('{' | '[')) || trimmed.len() > MAX_JSON_BYTES {
        return None;
    }
    let value: Value = serde_json::from_str(trimmed).ok()?;
    if let Some((grid, aligns, more)) = rows_table(&value) {
        let mut lines = md::grid_table(grid, &aligns, width, look);
        if more > 0 {
            lines.push(Line::styled(
                format!("… {more} more rows"),
                Style::new().add_modifier(Modifier::DIM),
            ));
        }
        return Some(lines);
    }
    // A short value reads better on one line than pretty-printed over many.
    let compact = serde_json::to_string(&value).ok()?;
    let text = if compact.chars().count() <= width.saturating_sub(4) {
        compact
    } else {
        serde_json::to_string_pretty(&value).ok()?
    };
    let syntax = hl.by_extension("json")?;
    Some(hl.lines(&(text + "\n"), syntax))
}

// An array of objects (database rows, API lists) reads as a table: header, rows, numbers right-aligned.
fn rows_table(value: &Value) -> Option<(Vec<Vec<String>>, Vec<Align>, usize)> {
    let rows = value.as_array().filter(|r| !r.is_empty())?;
    let objects: Vec<&serde_json::Map<String, Value>> =
        rows.iter().map(Value::as_object).collect::<Option<_>>()?;
    let mut keys: Vec<&String> = Vec::new();
    for object in &objects {
        for key in object.keys() {
            if !keys.contains(&key) {
                keys.push(key);
            }
        }
    }
    if keys.is_empty() || keys.len() > MAX_TABLE_COLUMNS {
        return None;
    }
    let shown = &objects[..objects.len().min(MAX_TABLE_ROWS)];
    let cells: usize = shown.len() * keys.len();
    let nested = shown
        .iter()
        .flat_map(|o| o.values())
        .filter(|v| v.is_array() || v.is_object())
        .count();
    // Mostly-nested rows lose their structure in a table; pretty JSON shows them better.
    if nested * 2 > cells {
        return None;
    }
    let mut grid = vec![keys.iter().map(|k| (*k).clone()).collect::<Vec<_>>()];
    for object in shown {
        grid.push(
            keys.iter()
                .map(|k| object.get(*k).map_or(String::new(), cell))
                .collect(),
        );
    }
    let aligns = keys
        .iter()
        .map(|k| {
            let numeric = shown
                .iter()
                .all(|o| o.get(*k).is_none_or(|v| v.is_number() || v.is_null()));
            if numeric { Align::Right } else { Align::Left }
        })
        .collect();
    Some((grid, aligns, objects.len() - shown.len()))
}

fn cell(value: &Value) -> String {
    let text = match value {
        Value::String(s) => s.clone(),
        Value::Null => "null".to_string(),
        other => other.to_string(),
    };
    truncate_cell(&text.replace('\n', " "))
}

fn truncate_cell(text: &str) -> String {
    truncate_cell_to(text, MAX_CELL_CHARS)
}

// Cuts to `max` characters with an ellipsis; used for table cells and one-line summaries.
pub fn truncate_cell_to(text: &str, max: usize) -> String {
    if text.chars().count() > max {
        let cut: String = text.chars().take(max.saturating_sub(1)).collect();
        format!("{cut}…")
    } else {
        text.to_string()
    }
}

// ---- semantic coloring for logs and test runs ----

struct Patterns {
    error: Regex,
    not_error: Regex,
    warn: Regex,
    not_warn: Regex,
    url: Regex,
    path: Regex,
    pass: Regex,
}

fn patterns() -> &'static Patterns {
    static P: OnceLock<Patterns> = OnceLock::new();
    P.get_or_init(|| {
        let re = |p: &str| Regex::new(p).expect("built-in pattern");
        // The boundaries exclude / . - so a path like src/errors/index.ts does not count as an error line.
        Patterns {
            error: re(r"(?i)(?:^|[^\w/.\-])(?:errors?|fatal|panic(?:ked)?|exception|traceback|fail(?:ed|ure|s)?|segfault)(?:$|[^\w/.\-])|✗|✘|ERR!|(?-i:\b[A-Z][A-Za-z]*(?:Error|Exception)\b)"),
            not_error: re(r"(?i)\b(?:0|no|zero|without)\s+(?:errors?|failures?|failed)\b|\b(?:errors?|failures?)\s*[:=]\s*0\b"),
            warn: re(r"(?i)(?:^|[^\w/.\-])(?:warn(?:ing)?s?|deprecated)(?:$|[^\w/.\-])|(?-i:\b[A-Z][A-Za-z]*Warning\b)"),
            not_warn: re(r"(?i)\b(?:0|no|zero)\s+warn(?:ing)?s?\b|\bwarn(?:ing)?s?\s*[:=]\s*0\b"),
            url: re(r#"https?://[^\s)>\]"']+"#),
            path: re(r"[\w@~+./-]+\.[A-Za-z][A-Za-z0-9]{0,7}:\d+(?::\d+)?"),
            pass: re(r"(?i)\b(?:passed|passing|succeeded|success(?:ful(?:ly)?)?)\b|✓|✔"),
        }
    })
}

// Also what "jump to next error" stops on, so the red lines and the jump targets always agree.
pub fn is_error(line: &str) -> bool {
    let p = patterns();
    p.error.is_match(line) && !p.not_error.is_match(line)
}

// Errors and warnings color the whole line; paths, URLs and "passed" color just their own words.
pub fn colorize(line: &str, look: &Look) -> Line<'static> {
    let (p, t) = (patterns(), &look.theme);
    let base = if is_error(line) {
        fg(t.red)
    } else if p.warn.is_match(line) && !p.not_warn.is_match(line) {
        fg(t.yellow)
    } else {
        Style::new()
    };
    let mut tokens: Vec<(usize, usize, Style)> = Vec::new();
    let mut add = |regex: &Regex, style: Style| {
        for m in regex.find_iter(line) {
            if tokens
                .iter()
                .all(|&(s, e, _)| m.end() <= s || m.start() >= e)
            {
                tokens.push((m.start(), m.end(), style));
            }
        }
    };
    add(&p.url, fg(t.blue).add_modifier(Modifier::UNDERLINED));
    add(&p.path, fg(t.aqua).add_modifier(Modifier::UNDERLINED));
    add(&p.pass, fg(t.green).add_modifier(Modifier::BOLD));
    tokens.sort_by_key(|&(start, ..)| start);

    let mut spans = Vec::new();
    let mut cursor = 0;
    for (start, end, style) in tokens {
        if start > cursor {
            spans.push(Span::styled(line[cursor..start].to_string(), base));
        }
        spans.push(Span::styled(line[start..end].to_string(), style));
        cursor = end;
    }
    if cursor < line.len() || spans.is_empty() {
        spans.push(Span::styled(line[cursor..].to_string(), base));
    }
    Line::from(spans)
}

// ---- diffs ----

pub fn diff_lines(call: &Call, hl: &Highlighter, look: &Look, width: usize) -> Vec<Line<'static>> {
    let t = &look.theme;
    let dim = Style::new().add_modifier(Modifier::DIM);
    let (added, removed) = call.diff_stats();
    let path = call
        .file_path
        .clone()
        .unwrap_or_else(|| call.summary.clone());
    let mut out = vec![Line::from(vec![
        Span::styled(path, Style::new().add_modifier(Modifier::BOLD)),
        Span::raw("  "),
        Span::styled(format!("+{added}"), fg(t.green)),
        Span::raw(" "),
        Span::styled(format!("-{removed}"), fg(t.red)),
    ])];
    let syntax = call.ext.as_deref().and_then(|e| hl.by_extension(e));
    // Stripes need a known background to blend into; without one only the markers and gutter are colored.
    let stripe = |color: Rgb| t.bg.map(|bg| blend(color, bg, 0.22));
    let (add_bg, del_bg) = (stripe(t.green), stripe(t.red));
    let last = call
        .patch
        .iter()
        .map(|h| h.old_start.max(h.new_start) + h.lines.len())
        .max()
        .unwrap_or(0);
    let digits = last.to_string().len().max(2);

    for hunk in &call.patch {
        out.push(Line::styled(
            format!("@@ line {} @@", hunk.new_start.max(1)),
            fg(t.aqua).add_modifier(Modifier::DIM),
        ));
        let code: Vec<&str> = hunk
            .lines
            .iter()
            .map(|l| l.chars().next().map_or("", |c| &l[c.len_utf8()..]))
            .collect();
        let mut highlighted = syntax
            .map(|s| hl.lines(&(code.join("\n") + "\n"), s))
            .unwrap_or_default()
            .into_iter();
        let (mut old, mut new) = (hunk.old_start, hunk.new_start);
        for (raw, text) in hunk.lines.iter().zip(&code) {
            let marker = raw.chars().next().unwrap_or(' ');
            let (old_no, new_no, bg) = match marker {
                '+' => {
                    new += 1;
                    (None, Some(new - 1), add_bg)
                }
                '-' => {
                    old += 1;
                    (Some(old - 1), None, del_bg)
                }
                _ => {
                    old += 1;
                    new += 1;
                    (Some(old - 1), Some(new - 1), None)
                }
            };
            let number =
                |n: Option<usize>| n.map_or(" ".repeat(digits), |n| format!("{n:>digits$}"));
            let marker_color = match marker {
                '+' => fg(t.green).add_modifier(Modifier::BOLD),
                '-' => fg(t.red).add_modifier(Modifier::BOLD),
                _ => dim,
            };
            let mut spans = vec![
                Span::styled(format!("{} {} ", number(old_no), number(new_no)), dim),
                Span::styled(format!("{marker} "), marker_color),
            ];
            let mut body = highlighted
                .next()
                .map(|l| l.spans)
                .unwrap_or_else(|| vec![Span::raw((*text).to_string())]);
            // Without stripes, removed code is dimmed so it reads as "gone".
            if marker == '-' && bg.is_none() {
                for span in &mut body {
                    span.style = span.style.add_modifier(Modifier::DIM);
                }
            }
            spans.extend(body);
            if let Some(bg) = bg {
                let used: usize = spans.iter().map(|s| s.content.width()).sum();
                spans.push(Span::raw(" ".repeat(width.saturating_sub(used))));
                for span in &mut spans {
                    span.style = span.style.bg(bg.color());
                }
            }
            out.push(Line::from(spans));
        }
    }
    out
}

fn blend(color: Rgb, base: Rgb, amount: f32) -> Rgb {
    let mix = |c: u8, b: u8| (f32::from(c) * amount + f32::from(b) * (1.0 - amount)) as u8;
    Rgb(
        mix(color.0, base.0),
        mix(color.1, base.1),
        mix(color.2, base.2),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{icons::Icons, parse::Calls, theme::Theme};
    use ratatui::style::Color;

    fn look(theme: Theme) -> Look {
        Look {
            icons: Icons::plain(),
            theme,
            flow: true,
        }
    }

    fn text(lines: &[Line<'static>]) -> Vec<String> {
        lines
            .iter()
            .map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect())
            .collect()
    }

    fn call(name: &str, input: &str, result_line: &str) -> Call {
        let mut calls = Calls::default();
        calls.feed(&format!(r#"{{"type":"assistant","message":{{"content":[{{"type":"tool_use","id":"t1","name":"{name}","input":{input}}}]}}}}"#));
        calls.feed(result_line);
        calls.list.remove(0)
    }

    #[test]
    fn splits_read_gutter() {
        assert_eq!(
            split_gutter("  155         return 1;"),
            ("  155 ", "        return 1;")
        );
        assert_eq!(split_gutter("no gutter"), ("", "no gutter"));
        assert_eq!(split_gutter("2026 was a year"), ("2026 ", "was a year"));
    }

    #[test]
    fn long_logs_keep_both_ends_but_file_reads_keep_the_start() {
        let look = look(Theme::default());
        let hl = Highlighter::new(&look.theme);
        let body: String = (1..=3000).map(|n| format!("line {n}\\n")).collect();
        let result = format!(
            r#"{{"type":"user","message":{{"content":[{{"type":"tool_result","tool_use_id":"t1","content":"{body}"}}]}}}}"#
        );
        let bash = text(&output_lines(&call("Bash", "{}", &result), &hl, &look, 80));
        assert_eq!(bash.len(), MAX_LINES + 1);
        assert_eq!(bash[0], "line 1");
        assert_eq!(bash[HEAD_LINES], "… 1000 lines hidden …");
        assert_eq!(bash.last().unwrap(), "line 3000");
        let read = text(&output_lines(&call("Read", "{}", &result), &hl, &look, 80));
        assert_eq!(read.last().unwrap(), "… 1000 more lines");
    }

    #[test]
    fn read_gutters_are_right_aligned() {
        assert_eq!(align_gutters(&["9 ", "10 ", ""]), [" 9 │ ", "10 │ ", ""]);
    }

    #[test]
    fn json_rows_become_a_table_and_objects_become_pretty_json() {
        let look = look(Theme::default());
        let hl = Highlighter::new(&look.theme);
        let rows = json_lines(
            r#"[{"role":"Manager","users":29},{"role":"General","users":13}]"#,
            &hl,
            &look,
            80,
        )
        .unwrap();
        let lines = text(&rows);
        assert_eq!(lines[1], "│ role    │ users │");
        assert_eq!(lines[3], "│ Manager │    29 │");
        let object = json_lines(
            r#"{"a":{"b":[1,2,3],"c":"a fairly long string value to force pretty printing"}}"#,
            &hl,
            &look,
            40,
        )
        .unwrap();
        assert!(text(&object).len() > 3, "long objects are pretty-printed");
        assert_eq!(
            text(&json_lines("[1,2,3]", &hl, &look, 80).unwrap()),
            ["[1,2,3]"]
        );
        assert!(json_lines("not json {", &hl, &look, 80).is_none());
    }

    #[test]
    fn table_columns_keep_the_original_key_order() {
        let look = look(Theme::default());
        let hl = Highlighter::new(&look.theme);
        let rows = json_lines(r#"[{"zeta":1,"alpha":"x"}]"#, &hl, &look, 80).unwrap();
        assert_eq!(text(&rows)[1], "│ zeta │ alpha │");
    }

    #[test]
    fn colors_errors_warnings_and_tokens_but_not_paths_or_zero_counts() {
        let look = look(Theme::default());
        let red = Color::Rgb(0xbf, 0x61, 0x6a);
        let line = colorize("TypeError: x is undefined", &look);
        assert_eq!(line.spans[0].style.fg, Some(red));
        assert_ne!(
            colorize("src/errors/index.ts listed", &look).spans[0]
                .style
                .fg,
            Some(red)
        );
        assert_ne!(
            colorize("0 errors, 0 warnings", &look).spans[0].style.fg,
            Some(red)
        );
        let yellow = Color::Rgb(0xeb, 0xcb, 0x8b);
        assert_eq!(
            colorize("DeprecationWarning: old api", &look).spans[0]
                .style
                .fg,
            Some(yellow)
        );
        assert_ne!(
            colorize("const handleError = fn", &look).spans[0].style.fg,
            Some(red),
            "lower-case identifiers are not errors"
        );
        assert_eq!(
            colorize("npm warn deprecated foo", &look).spans[0].style.fg,
            Some(yellow)
        );

        let mixed = colorize("FAIL src/a.ts:12:3 see https://x.dev/y", &look);
        let by_text = |needle: &str| {
            mixed
                .spans
                .iter()
                .find(|s| s.content.contains(needle))
                .unwrap()
        };
        assert_eq!(
            by_text("src/a.ts:12:3").style.fg,
            Some(Color::Rgb(0x96, 0xb5, 0xb4))
        );
        assert!(
            by_text("https://x.dev/y")
                .style
                .add_modifier
                .contains(Modifier::UNDERLINED)
        );
        assert_eq!(
            colorize("12 passed", &look).spans.last().unwrap().style.fg,
            Some(Color::Rgb(0xa3, 0xbe, 0x8c))
        );
    }

    #[test]
    fn edit_results_become_numbered_diffs() {
        let call = call(
            "Edit",
            r#"{"file_path":"/p/a.rs"}"#,
            r#"{"type":"user","toolUseResult":{"structuredPatch":[{"oldStart":10,"newStart":10,"lines":[" keep","-old","+new","+extra"]}]},"message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"The file /p/a.rs has been updated."}]}}"#,
        );
        assert_eq!(call.diff_stats(), (2, 1));
        let look = look(Theme::default());
        let hl = Highlighter::new(&look.theme);
        let lines = text(&diff_lines(&call, &hl, &look, 60));
        assert_eq!(lines[0], "/p/a.rs  +2 -1");
        assert_eq!(lines[1], "@@ line 10 @@");
        assert_eq!(lines[2], "10 10   keep");
        assert_eq!(lines[3], "11    - old");
        assert_eq!(lines[4], "   11 + new");
        assert_eq!(lines[5], "   12 + extra");
    }

    #[test]
    fn striped_diffs_fill_the_width_when_the_theme_has_a_background() {
        let call = call(
            "Edit",
            r#"{"file_path":"/p/a.rs"}"#,
            r#"{"type":"user","toolUseResult":{"structuredPatch":[{"oldStart":1,"newStart":1,"lines":["+new"]}]},"message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"ok"}]}}"#,
        );
        let look = look(Theme::gruvbox());
        let hl = Highlighter::new(&look.theme);
        let lines = diff_lines(&call, &hl, &look, 40);
        let added = lines.last().unwrap();
        assert_eq!(
            added.spans.iter().map(|s| s.content.width()).sum::<usize>(),
            40
        );
        assert!(added.spans.iter().all(|s| s.style.bg.is_some()));
    }

    #[test]
    fn created_files_and_images_are_described() {
        let created = call(
            "Write",
            r#"{"file_path":"/p/new.txt"}"#,
            r#"{"type":"user","toolUseResult":{"type":"create","structuredPatch":[],"content":"one\ntwo"},"message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"created"}]}}"#,
        );
        assert_eq!(created.diff_stats(), (2, 0));
        let shot = call(
            "Read",
            r#"{"file_path":"/p/s.png"}"#,
            r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":[{"type":"image","source":{"type":"base64","media_type":"image/png","data":"QUJDREVGR0g="}}]}]}}"#,
        );
        let look = look(Theme::default());
        let hl = Highlighter::new(&look.theme);
        assert_eq!(
            text(&output_lines(&shot, &hl, &look, 80)),
            ["▣ image/png · 8 B"]
        );
    }

    #[test]
    fn mcp_markdown_results_render_fences_and_headings() {
        let mcp = call(
            "mcp__chrome-devtools__evaluate_script",
            "{}",
            r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"Script ran:\n```json\n[1]\n```\n## Console errors\nnone"}]}}"#,
        );
        let look = look(Theme::default());
        let hl = Highlighter::new(&look.theme);
        let lines = text(&output_lines(&mcp, &hl, &look, 80));
        assert!(lines.contains(&"Console errors".to_string()), "{lines:?}");
        assert!(lines.contains(&"  [1]".to_string()), "{lines:?}");
    }
}
