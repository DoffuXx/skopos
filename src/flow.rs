use crate::{
    highlight::Highlighter,
    parse::{Call, Status},
    pipeline::{self, CiLog, Heredoc, Piece, StepState},
    theme::Rgb,
    ui::Look,
};
use ratatui::{
    style::{Modifier, Style},
    text::{Line, Span},
};
use unicode_width::UnicodeWidthStr;

const MAX_STEP_NAME: usize = 28;
// A long here-document (a whole file written from a heredoc) shows this many lines, then says how many more.
const MAX_DOC_LINES: usize = 40;

pub struct Chip {
    pub label: String,
    pub bg: Rgb,
}

// A row of pills joined by a line, started on a new row when the next one would not fit.
pub fn chips(items: &[Chip], width: usize, look: &Look) -> Vec<Line<'static>> {
    let (left, right) = (look.icons.cap_left, look.icons.cap_right);
    let link = "─";
    let mut rows: Vec<Vec<&Chip>> = vec![Vec::new()];
    let mut used = 0;
    for chip in items {
        let needed = chip.label.width() + 2 + left.width() + right.width() + link.width();
        if used + needed > width && used > 0 {
            rows.push(Vec::new());
            used = 0;
        }
        rows.last_mut().expect("rows is never empty").push(chip);
        used += needed;
    }
    rows.iter()
        .map(|row| {
            let mut spans = Vec::new();
            for (i, chip) in row.iter().enumerate() {
                if i > 0 {
                    spans.push(Span::styled(link, Style::new().fg(look.theme.dim.color())));
                }
                let end = Style::new().fg(chip.bg.color());
                let body = Style::new()
                    .fg(crate::style::ink(chip.bg))
                    .bg(chip.bg.color())
                    .add_modifier(Modifier::BOLD);
                if !left.is_empty() {
                    spans.push(Span::styled(left, end));
                }
                spans.push(Span::styled(format!(" {} ", chip.label), body));
                if !right.is_empty() {
                    spans.push(Span::styled(right, end));
                }
            }
            Line::from(spans)
        })
        .collect()
}

pub fn duration(ms: i64) -> String {
    match ms {
        ..1000 => "<1s".to_string(),
        1000..60_000 => format!("{:.1}s", ms as f64 / 1000.0),
        _ => format!("{}m{:02}s", ms / 60_000, ms / 1000 % 60),
    }
}

fn shorten(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let cut: String = text.chars().take(max - 1).collect();
    format!("{cut}…")
}

// `gh run view --log` puts the job name in front of every step; it is said once instead of on each.
pub fn shared_job(log: &CiLog) -> Option<String> {
    let job = log.steps.first()?.name.split_whitespace().next()?;
    log.steps
        .iter()
        .all(|s| {
            let mut words = s.name.split_whitespace();
            words.next() == Some(job) && words.next().is_some()
        })
        .then(|| job.to_string())
}

pub fn without_job<'a>(name: &'a str, job: Option<&str>) -> &'a str {
    match job {
        Some(job) => name.strip_prefix(job).unwrap_or(name).trim(),
        None => name,
    }
}

// The top of a CI log: one chip per step, green, yellow or red, with how long it took.
pub fn ci_strip(log: &CiLog, look: &Look, width: usize) -> Vec<Line<'static>> {
    let (t, icons) = (&look.theme, &look.icons);
    let shared = shared_job(log);
    let total: i64 = log.steps.iter().filter_map(|s| s.ms).sum();
    let mut heading = format!("{}CI", icons.flow_link);
    if let Some(job) = &shared {
        heading.push_str(&format!(" · {job}"));
    }
    heading.push_str(&format!(" · {} steps", log.steps.len()));
    if total > 0 {
        heading.push_str(&format!(" · {}", duration(total)));
    }
    let mut items = vec![Chip {
        label: heading,
        bg: t.aqua,
    }];
    for step in &log.steps {
        let (icon, bg) = match step.state {
            StepState::Ok => (icons.ok, t.green),
            StepState::Warn => (icons.warn, t.yellow),
            StepState::Failed => (icons.error, t.red),
        };
        let name = without_job(&step.name, shared.as_deref());
        let mut label = format!("{icon} {}", shorten(name, MAX_STEP_NAME));
        if let Some(ms) = step.ms {
            label.push_str(&format!(" {}", duration(ms)));
        }
        items.push(Chip { label, bg });
    }
    let mut lines = chips(&items, width, look);
    lines.push(Line::raw(""));
    lines
}

// A pipeline drawn as a rail: each stage hangs off it, the connector says how data or control reaches the
// stage, and the last node is the result. Everything on it is read from the command and the call's status.
pub fn rail(pieces: &[Piece], call: &Call, hl: &Highlighter, look: &Look) -> Vec<Line<'static>> {
    let (t, icons) = (&look.theme, &look.icons);
    let fg = |c: Rgb| Style::new().fg(c.color());
    let dim = fg(t.dim);
    let note_style = dim.add_modifier(Modifier::ITALIC);
    let stages = pieces.len();
    let piped = pieces.iter().any(|p| matches!(p.op, "|" | "|&"));
    let what = if stages == 1 {
        "command".to_string()
    } else if piped {
        format!("pipeline · {stages} stages")
    } else {
        format!("script · {stages} commands")
    };
    let heading = Chip {
        label: format!("{}{what}", icons.flow_link),
        bg: t.aqua,
    };
    let mut lines = chips(&[heading], usize::MAX, look);
    let syntax = hl.by_extension("sh");
    for (i, piece) in pieces.iter().enumerate() {
        // The connector is how this stage is reached: data flows in, or control passes on success or failure.
        let (mark, mark_style, meaning) = match piece.op {
            "" => (icons.flow_node, fg(t.aqua), None),
            "|" => ("○", fg(t.blue), None),
            "|&" => ("○", fg(t.blue), Some("stderr piped too")),
            "&&" => (icons.ok, fg(t.green), Some("on success")),
            "||" => (icons.error, fg(t.red), Some("on failure")),
            _ => ("·", dim, Some("then")),
        };
        let branch = if i == 0 { "╭─" } else { "├─" };
        let mut spans = vec![
            Span::styled(branch, dim),
            Span::styled(mark, mark_style),
            Span::raw(" "),
            Span::styled(icons.stage(&piece.text), fg(t.purple)),
        ];
        // A stage can span lines (a quoted multi-line argument, a `\` continuation): the rest hang under the first.
        let mut text_lines: Vec<Vec<Span<'static>>> = match syntax {
            Some(syntax) => hl
                .lines(&piece.text, syntax)
                .into_iter()
                .map(|l| l.spans)
                .collect(),
            None => piece
                .text
                .lines()
                .map(|l| vec![Span::raw(l.to_string())])
                .collect(),
        };
        if text_lines.is_empty() {
            text_lines.push(Vec::new());
        }
        let rest = text_lines.split_off(1);
        spans.extend(text_lines.remove(0));
        let notes: Vec<String> = meaning
            .map(str::to_string)
            .into_iter()
            .chain(pipeline::annotate(&piece.text))
            .collect();
        if !notes.is_empty() {
            spans.push(Span::styled(
                format!("   {}", notes.join(" · ")),
                note_style,
            ));
        }
        lines.push(Line::from(spans));
        for more in rest {
            let mut line = vec![Span::styled("│     ", dim)];
            line.extend(more);
            lines.push(Line::from(line));
        }
        for doc in &piece.docs {
            lines.extend(doc_block(doc, &piece.text, hl, look));
        }
    }
    let (mark, color, verdict) = match call.status {
        Status::Ok => (icons.ok, t.green, "done"),
        Status::Error => (icons.error, t.red, "failed"),
        Status::Running => (icons.running, t.yellow, "running"),
    };
    let out = call.output.lines().count();
    let mut result = format!("{verdict} · {}", count(out, "line"));
    if out == 0 {
        result = format!("{verdict} · no output");
    }
    let err = call.stderr.lines().count();
    if err > 0 {
        result.push_str(&format!(" · stderr {}", count(err, "line")));
    }
    lines.push(Line::from(vec![
        Span::styled("╰─", dim),
        Span::styled(mark, fg(color).add_modifier(Modifier::BOLD)),
        Span::raw(" "),
        Span::styled(result, fg(color)),
    ]));
    lines
}

// A here-document drawn as a bracketed block under its stage, highlighted in the language it is written in.
fn doc_block(doc: &Heredoc, stage: &str, hl: &Highlighter, look: &Look) -> Vec<Line<'static>> {
    let dim = Style::new().fg(look.theme.dim.color());
    let note = dim.add_modifier(Modifier::ITALIC);
    let lang = pipeline::doc_language(stage, &doc.tag);
    let syntax = lang
        .as_deref()
        .and_then(|ext| hl.by_extension(ext))
        .or_else(|| hl.detect(&doc.body));
    let body: Vec<&str> = doc.body.lines().collect();
    let what = if doc.as_argument {
        "text passed as an argument"
    } else {
        "here-document"
    };
    let size = if body.is_empty() {
        "empty".to_string()
    } else {
        count(body.len(), "line")
    };
    let language = lang.map(|l| format!(" · {l}")).unwrap_or_default();
    let mut out = vec![Line::from(vec![
        Span::styled("│   ", dim),
        Span::styled(format!("╭─ {what} ‹{}›{language} · {size}", doc.tag), note),
    ])];
    let shown = &body[..body.len().min(MAX_DOC_LINES)];
    let highlighted = syntax.map(|s| hl.lines(&(shown.join("\n") + "\n"), s));
    for (n, raw) in shown.iter().enumerate() {
        let mut spans = vec![Span::styled("│   │ ", dim)];
        match highlighted.as_ref().and_then(|h| h.get(n)) {
            Some(line) => spans.extend(line.spans.clone()),
            None => spans.push(Span::raw(raw.to_string())),
        }
        out.push(Line::from(spans));
    }
    if body.len() > MAX_DOC_LINES {
        let more = format!("… {} more lines", body.len() - MAX_DOC_LINES);
        out.push(Line::from(vec![
            Span::styled("│   │ ", dim),
            Span::styled(more, note),
        ]));
    }
    out.push(Line::from(Span::styled("│   ╰─", dim)));
    out
}

fn count(n: usize, noun: &str) -> String {
    format!("{n} {noun}{}", if n == 1 { "" } else { "s" })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{icons::Icons, theme::Theme};

    fn look(icons: Icons) -> Look {
        Look {
            icons,
            theme: Theme::default(),
            flow: true,
        }
    }

    fn text(line: &Line) -> String {
        line.spans.iter().map(|s| s.content.as_ref()).collect()
    }

    #[test]
    fn chips_are_pills_with_rounded_ends_joined_by_a_line() {
        let look = look(Icons::nerd());
        let (a, b) = (Rgb(1, 2, 3), Rgb(9, 8, 7));
        let items = [
            Chip {
                label: "one".into(),
                bg: a,
            },
            Chip {
                label: "two".into(),
                bg: b,
            },
        ];
        let rows = chips(&items, 80, &look);
        assert_eq!(rows.len(), 1);
        let spans = &rows[0].spans;
        assert_eq!(
            text(&rows[0]),
            "\u{e0b6} one \u{e0b4}─\u{e0b6} two \u{e0b4}"
        );
        // The ends are drawn in the chip's color on the plain background, so the pill has no seam or sharp point.
        assert_eq!(
            (spans[0].style.fg, spans[0].style.bg),
            (Some(a.color()), None)
        );
        assert_eq!(
            (spans[4].style.fg, spans[4].style.bg),
            (Some(b.color()), None)
        );
        assert!(!text(&rows[0]).contains('\u{e0b0}'));
    }

    #[test]
    fn chips_wrap_to_a_new_row_instead_of_overflowing() {
        let look = look(Icons::plain());
        let items: Vec<Chip> = (0..6)
            .map(|i| Chip {
                label: format!("step {i}"),
                bg: Rgb(0, 0, 0),
            })
            .collect();
        let rows = chips(&items, 30, &look);
        assert!(rows.len() > 1);
        assert!(
            rows.iter().all(|r| text(r).width() <= 30),
            "{:?}",
            rows.iter().map(text).collect::<Vec<_>>()
        );
    }

    #[test]
    fn the_job_name_is_shared_only_when_every_step_has_it() {
        use crate::pipeline::CiStep;
        let step = |n: &str| CiStep {
            name: n.into(),
            state: StepState::Ok,
            ms: None,
        };
        let log = |names: &[&str]| CiLog {
            items: vec![],
            steps: names.iter().map(|n| step(n)).collect(),
        };
        assert_eq!(
            shared_job(&log(&["build Set up job", "build Run tests"])).as_deref(),
            Some("build")
        );
        assert_eq!(
            shared_job(&log(&["build Set up job", "test Run tests"])),
            None
        );
        // A single-word step name is the step itself, not job + step.
        assert_eq!(shared_job(&log(&["build", "build Run"])), None);
        assert_eq!(without_job("build Run tests", Some("build")), "Run tests");
        assert_eq!(without_job("Run tests", None), "Run tests");
    }

    #[test]
    fn durations_read_naturally() {
        assert_eq!(duration(40), "<1s");
        assert_eq!(duration(1500), "1.5s");
        assert_eq!(duration(75_000), "1m15s");
    }
}
