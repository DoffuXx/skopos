// JSON as a tree you can scan: one guide per nesting level, short objects and arrays folded onto one line,
// long strings wrapped under their key, and a string's own line breaks shown as line breaks.
use crate::{
    style::{self, Syntax},
    ui::Look,
};
use ratatui::{
    style::Style,
    text::{Line, Span},
};
use serde_json::Value;
use unicode_width::UnicodeWidthChar;

// Children shown per object or array, and string lines shown per value; the rest is counted, not drawn.
const MAX_CHILDREN: usize = 100;
const MAX_STRING_LINES: usize = 60;
// The narrowest a wrapped string is cut to, however deep it sits.
const MIN_ROOM: usize = 24;

struct Ctx<'a> {
    look: &'a Look,
    width: usize,
}

impl Ctx<'_> {
    fn style(&self, kind: Syntax) -> Style {
        style::syntax(&self.look.theme, kind)
    }

    fn span(&self, kind: Syntax, text: impl Into<String>) -> Span<'static> {
        Span::styled(text.into(), self.style(kind))
    }

    fn guides(&self, depth: usize) -> Span<'static> {
        self.span(Syntax::Guide, "│ ".repeat(depth))
    }
}

pub fn lines(value: &Value, look: &Look, width: usize) -> Vec<Line<'static>> {
    let ctx = Ctx { look, width };
    let mut out = Vec::new();
    node(&ctx, value, None, 0, false, &mut out);
    out
}

fn node(
    ctx: &Ctx,
    value: &Value,
    key: Option<&str>,
    depth: usize,
    comma: bool,
    out: &mut Vec<Line<'static>>,
) {
    let mut head = vec![ctx.guides(depth)];
    if let Some(key) = key {
        head.push(ctx.span(Syntax::Key, format!("\"{}\"", escape(key))));
        head.push(ctx.span(Syntax::Punct, ": "));
    }
    let tail = if comma { "," } else { "" };
    let used: usize = head.iter().map(Span::width).sum();

    match value {
        Value::String(s) => string(ctx, s, head, used, tail, depth, out),
        Value::Array(items) if !items.is_empty() => container(
            ctx,
            value,
            head,
            used,
            tail,
            depth,
            out,
            '[',
            ']',
            |ctx, depth, out| {
                for (i, item) in items.iter().take(MAX_CHILDREN).enumerate() {
                    let last = i + 1 == items.len();
                    node(ctx, item, None, depth, !last, out);
                }
                more(ctx, items.len(), depth, out);
            },
        ),
        Value::Object(map) if !map.is_empty() => container(
            ctx,
            value,
            head,
            used,
            tail,
            depth,
            out,
            '{',
            '}',
            |ctx, depth, out| {
                for (i, (k, v)) in map.iter().take(MAX_CHILDREN).enumerate() {
                    let last = i + 1 == map.len();
                    node(ctx, v, Some(k), depth, !last, out);
                }
                more(ctx, map.len(), depth, out);
            },
        ),
        other => {
            head.extend(scalar(ctx, other));
            head.push(ctx.span(Syntax::Punct, tail));
            out.push(Line::from(head));
        }
    }
}

// Opens a container on its own line unless the whole of it fits after the key.
#[allow(clippy::too_many_arguments)]
fn container(
    ctx: &Ctx,
    value: &Value,
    mut head: Vec<Span<'static>>,
    used: usize,
    tail: &str,
    depth: usize,
    out: &mut Vec<Line<'static>>,
    open: char,
    close: char,
    children: impl FnOnce(&Ctx, usize, &mut Vec<Line<'static>>),
) {
    if let Some(flat) = inline(ctx, value) {
        let width: usize = flat.iter().map(Span::width).sum();
        if used + width + tail.len() <= ctx.width {
            head.extend(flat);
            head.push(ctx.span(Syntax::Punct, tail));
            out.push(Line::from(head));
            return;
        }
    }
    head.push(ctx.span(Syntax::Punct, open.to_string()));
    out.push(Line::from(head));
    children(ctx, depth + 1, out);
    out.push(Line::from(vec![
        ctx.guides(depth),
        ctx.span(Syntax::Punct, format!("{close}{tail}")),
    ]));
}

fn more(ctx: &Ctx, total: usize, depth: usize, out: &mut Vec<Line<'static>>) {
    if total > MAX_CHILDREN {
        out.push(Line::from(vec![
            ctx.guides(depth),
            Span::styled(format!("… {} more", total - MAX_CHILDREN), style::muted()),
        ]));
    }
}

fn scalar(ctx: &Ctx, value: &Value) -> Vec<Span<'static>> {
    match value {
        Value::Number(n) => vec![ctx.span(Syntax::Num, n.to_string())],
        Value::Bool(b) => vec![ctx.span(Syntax::Literal, b.to_string())],
        Value::Null => vec![ctx.span(Syntax::Literal, "null")],
        Value::String(s) => vec![ctx.span(Syntax::Str, format!("\"{}\"", escape(s)))],
        Value::Array(_) => vec![ctx.span(Syntax::Punct, "[]")],
        Value::Object(_) => vec![ctx.span(Syntax::Punct, "{}")],
    }
}

// The whole value on one line, `{"a": 1, "b": [1, 2]}`; None when a string inside holds a line break.
fn inline(ctx: &Ctx, value: &Value) -> Option<Vec<Span<'static>>> {
    Some(match value {
        Value::Array(items) => {
            let mut spans = vec![ctx.span(Syntax::Punct, "[")];
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    spans.push(ctx.span(Syntax::Punct, ", "));
                }
                spans.extend(inline(ctx, item)?);
            }
            spans.push(ctx.span(Syntax::Punct, "]"));
            spans
        }
        Value::Object(map) => {
            let mut spans = vec![ctx.span(Syntax::Punct, "{")];
            for (i, (k, v)) in map.iter().enumerate() {
                if i > 0 {
                    spans.push(ctx.span(Syntax::Punct, ", "));
                }
                spans.push(ctx.span(Syntax::Key, format!("\"{}\"", escape(k))));
                spans.push(ctx.span(Syntax::Punct, ": "));
                spans.extend(inline(ctx, v)?);
            }
            spans.push(ctx.span(Syntax::Punct, "}"));
            spans
        }
        Value::String(s) if s.contains('\n') => return None,
        other => scalar(ctx, other),
    })
}

// A string that does not fit wraps under its opening quote; its own line breaks start new lines, marked `↵`.
fn string(
    ctx: &Ctx,
    text: &str,
    head: Vec<Span<'static>>,
    used: usize,
    tail: &str,
    depth: usize,
    out: &mut Vec<Line<'static>>,
) {
    let room = ctx
        .width
        .saturating_sub(used + 2 + tail.len())
        .max(MIN_ROOM);
    let segments: Vec<&str> = text.split('\n').collect();
    if segments.len() == 1 && width_of(&escape(text)) <= room {
        let mut spans = head;
        spans.push(ctx.span(Syntax::Str, format!("\"{}\"", escape(text))));
        spans.push(ctx.span(Syntax::Punct, tail));
        out.push(Line::from(spans));
        return;
    }
    let mut pieces: Vec<(String, bool)> = Vec::new();
    for (i, segment) in segments.iter().enumerate() {
        let broke = i + 1 < segments.len();
        let parts = chunks(&escape(segment), room);
        let count = parts.len();
        for (j, part) in parts.into_iter().enumerate() {
            pieces.push((part, broke && j + 1 == count));
        }
    }
    let total = pieces.len();
    let last = total.min(MAX_STRING_LINES);
    for (i, (piece, newline)) in pieces.into_iter().take(MAX_STRING_LINES).enumerate() {
        let mut spans = if i == 0 {
            let mut spans = head.clone();
            spans.push(ctx.span(Syntax::Str, "\""));
            spans
        } else {
            vec![ctx.guides(depth), ctx.span(Syntax::Str, " ")]
        };
        spans.push(ctx.span(Syntax::Str, piece));
        if newline {
            spans.push(Span::styled("↵", style::muted()));
        }
        if i + 1 == last {
            if total > last {
                spans.push(Span::styled(
                    format!(" … {} more lines", total - last),
                    style::muted(),
                ));
            } else {
                spans.push(ctx.span(Syntax::Str, "\""));
                spans.push(ctx.span(Syntax::Punct, tail));
            }
        }
        out.push(Line::from(spans));
    }
}

fn escape(text: &str) -> String {
    text.replace('\\', "\\\\").replace('"', "\\\"")
}

fn width_of(text: &str) -> usize {
    text.chars().map(|c| c.width().unwrap_or(0)).sum()
}

// Cuts text into pieces of at most `room` columns.
fn chunks(text: &str, room: usize) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut used = 0;
    for c in text.chars() {
        let w = c.width().unwrap_or(0);
        if used + w > room {
            out.push(String::new());
            used = 0;
        }
        out.last_mut().expect("never empty").push(c);
        used += w;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{icons::Icons, theme::Theme};

    fn look() -> Look {
        Look {
            icons: Icons::plain(),
            theme: Theme::default(),
            flow: true,
        }
    }

    fn render(json: &str, width: usize) -> Vec<String> {
        let value: Value = serde_json::from_str(json).unwrap();
        lines(&value, &look(), width)
            .iter()
            .map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect())
            .collect()
    }

    #[test]
    fn short_values_fold_onto_one_line() {
        assert_eq!(render("[1,2,3]", 80), ["[1, 2, 3]"]);
        assert_eq!(
            render(r#"{"a":1,"b":[true,null]}"#, 80),
            [r#"{"a": 1, "b": [true, null]}"#]
        );
        assert_eq!(render("{}", 80), ["{}"]);
    }

    #[test]
    fn long_objects_open_with_a_guide_per_level_and_keep_their_commas() {
        let lines = render(
            r#"{"name":"skopos","deps":{"serde":"1","regex":"1"},"tags":["a","b"]}"#,
            30,
        );
        assert_eq!(
            lines,
            [
                "{",
                "│ \"name\": \"skopos\",",
                "│ \"deps\": {",
                "│ │ \"serde\": \"1\",",
                "│ │ \"regex\": \"1\"",
                "│ },",
                "│ \"tags\": [\"a\", \"b\"]",
                "}"
            ]
        );
    }

    #[test]
    fn long_strings_wrap_and_line_breaks_become_lines() {
        let lines = render(
            r#"{"msg":"one\ntwo three four five six seven eight nine ten eleven twelve"}"#,
            36,
        );
        assert_eq!(lines[1], "│ \"msg\": \"one↵");
        assert!(lines.len() > 4, "{lines:?}");
        assert!(
            lines.last().unwrap() == "}" && lines[lines.len() - 2].ends_with('"'),
            "{lines:?}"
        );
        assert!(lines.iter().all(|l| width_of(l) <= 40), "{lines:?}");
    }

    #[test]
    fn huge_arrays_are_cut_and_counted() {
        let json = format!(
            "[{}]",
            (0..150)
                .map(|i| i.to_string())
                .collect::<Vec<_>>()
                .join(",")
        );
        let lines = render(&json, 20);
        assert_eq!(lines.len(), MAX_CHILDREN + 3);
        assert_eq!(lines[MAX_CHILDREN + 1], "│ … 50 more");
    }
}
