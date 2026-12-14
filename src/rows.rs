use ratatui::{
    style::{Modifier, Style},
    text::{Line, Span, Text},
};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

const CONTINUATION: &str = "↪ ";
// Below this a row cannot hold the marker plus one character, so wrapping would never advance.
const MIN_WIDTH: usize = 8;

// Wraps by hand (not Paragraph's Wrap) so continuation rows carry a marker and a row is exactly one screen line;
// scrolling, search and jump-to-error can then count rows instead of guessing.
pub fn wrap(text: Text<'static>, width: usize) -> Text<'static> {
    let width = width.max(MIN_WIDTH);
    let marker = CONTINUATION.width();
    let mut rows = Vec::with_capacity(text.lines.len());
    for line in text.lines {
        if line.width() <= width {
            rows.push(line);
            continue;
        }
        let new_row = |spans| Line {
            style: line.style,
            alignment: line.alignment,
            spans,
        };
        let mut row: Vec<Span<'static>> = Vec::new();
        let (mut used, mut first) = (0, true);
        for span in &line.spans {
            let mut piece = String::new();
            for c in span.content.chars() {
                let w = c.width().unwrap_or(0);
                if used + w > width {
                    if !piece.is_empty() {
                        row.push(Span::styled(std::mem::take(&mut piece), span.style));
                    }
                    rows.push(new_row(std::mem::take(&mut row)));
                    first = false;
                    row.push(Span::styled(
                        CONTINUATION,
                        Style::new().add_modifier(Modifier::DIM),
                    ));
                    used = marker;
                }
                piece.push(c);
                used += w;
            }
            if !piece.is_empty() {
                row.push(Span::styled(piece, span.style));
            }
        }
        debug_assert!(!first, "a line wider than the width must have wrapped");
        rows.push(new_row(row));
    }
    Text::from(rows)
}

pub fn plain(line: &Line) -> String {
    line.spans.iter().map(|s| s.content.as_ref()).collect()
}

// Indexes of the rows the predicate accepts.
pub fn find(text: &Text, hit: impl Fn(&str) -> bool) -> Vec<usize> {
    text.lines
        .iter()
        .enumerate()
        .filter(|(_, line)| hit(&plain(line)))
        .map(|(i, _)| i)
        .collect()
}

// ASCII-only folding keeps byte offsets identical between the row and its lowercase copy.
pub fn contains_ci(line: &str, query: &str) -> bool {
    !query.is_empty()
        && line
            .to_ascii_lowercase()
            .contains(&query.to_ascii_lowercase())
}

// Reverses every match of the query, splitting spans so the rest of each span keeps its colors.
pub fn mark(text: &mut Text<'static>, query: &str, hit: Style) {
    if query.is_empty() {
        return;
    }
    let needle = query.to_ascii_lowercase();
    for line in &mut text.lines {
        let haystack = plain(line).to_ascii_lowercase();
        let ranges: Vec<(usize, usize)> = haystack
            .match_indices(&needle)
            .map(|(start, m)| (start, start + m.len()))
            .collect();
        if ranges.is_empty() {
            continue;
        }
        let mut spans = Vec::with_capacity(line.spans.len() + ranges.len() * 2);
        let mut offset = 0;
        for span in std::mem::take(&mut line.spans) {
            let (start, end) = (offset, offset + span.content.len());
            offset = end;
            let mut at = start;
            for &(from, to) in &ranges {
                if to <= at || from >= end {
                    continue;
                }
                let (from, to) = (from.max(at), to.min(end));
                if from > at {
                    spans.push(Span::styled(
                        span.content[at - start..from - start].to_string(),
                        span.style,
                    ));
                }
                spans.push(Span::styled(
                    span.content[from - start..to - start].to_string(),
                    span.style.patch(hit),
                ));
                at = to;
            }
            if at < end {
                spans.push(Span::styled(
                    span.content[at - start..].to_string(),
                    span.style,
                ));
            }
        }
        line.spans = spans;
    }
}

// OSC 52 asks the terminal itself to set the clipboard, so it also works over SSH and inside WSL.
pub fn copy_sequence(text: &str) -> String {
    format!("\x1b]52;c;{}\x07", base64(text.as_bytes()))
}

fn base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, b)| n | u32::from(*b) << (16 - 8 * i));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(TABLE[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::style::Color;

    fn rows(text: &Text) -> Vec<String> {
        text.lines.iter().map(plain).collect()
    }

    #[test]
    fn long_lines_wrap_with_a_marker_and_lose_nothing() {
        let long = "abcdefghij".repeat(5);
        let wrapped = wrap(
            Text::from(vec![Line::raw(long.clone()), Line::raw("short")]),
            20,
        );
        let rows = rows(&wrapped);
        assert!(rows.iter().all(|r| r.width() <= 20), "{rows:?}");
        assert_eq!(rows.last().unwrap(), "short");
        assert!(rows[1].starts_with("↪ "), "{rows:?}");
        let joined: String = rows[..rows.len() - 1]
            .iter()
            .map(|r| r.trim_start_matches("↪ "))
            .collect();
        assert_eq!(joined, long);
    }

    #[test]
    fn wrapping_keeps_each_spans_style() {
        let red = Style::new().fg(Color::Red);
        let line = Line::from(vec![Span::raw("ab"), Span::styled("c".repeat(30), red)]);
        let wrapped = wrap(Text::from(line), 12);
        assert!(wrapped.lines.len() > 2);
        assert!(wrapped.lines[1].spans.iter().any(|s| s.style == red));
    }

    #[test]
    fn matches_are_highlighted_across_span_boundaries() {
        let hit = Style::new().bg(Color::Yellow);
        let red = Style::new().fg(Color::Red);
        let mut text = Text::from(Line::from(vec![
            Span::raw("an Err"),
            Span::styled("or here", red),
        ]));
        mark(&mut text, "error", hit);
        let reversed: String = text.lines[0]
            .spans
            .iter()
            .filter(|s| s.style.bg == hit.bg)
            .map(|s| s.content.as_ref())
            .collect();
        assert_eq!(reversed, "Error");
        assert_eq!(rows(&text), ["an Error here"]);
        let tail = text.lines[0].spans.last().unwrap();
        assert_eq!(tail.style, red, "the unmatched rest keeps its color");
    }

    #[test]
    fn finds_rows_case_insensitively() {
        let text = Text::from(vec![
            Line::raw("one"),
            Line::raw("Two"),
            Line::raw("TWO again"),
        ]);
        assert_eq!(find(&text, |l| contains_ci(l, "two")), [1, 2]);
        assert!(!contains_ci("anything", ""));
    }

    #[test]
    fn base64_matches_the_rfc_examples() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"hello"), "aGVsbG8=");
        assert_eq!(copy_sequence("hi"), "\x1b]52;c;aGk=\x07");
    }
}
