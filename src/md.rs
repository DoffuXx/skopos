use crate::{highlight::Highlighter, ui::Look};
use ratatui::{
    style::{Modifier, Style},
    text::{Line, Span},
};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

// Narrower columns than this are unreadable, so shrinking stops here and the table overflows instead.
const MIN_COLUMN: usize = 6;

// Renders the small Markdown subset that shows up in narration: tables, fenced code, headings,
// and inline **bold** / `code`. Anything else passes through as plain text.
pub fn render(text: &str, width: usize, hl: &Highlighter, look: &Look) -> Vec<Line<'static>> {
    let lines: Vec<&str> = text.lines().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let trimmed = lines[i].trim_start();
        if let Some(info) = trimmed.strip_prefix("```") {
            let mut code = Vec::new();
            i += 1;
            while i < lines.len() && !lines[i].trim_start().starts_with("```") {
                code.push(lines[i]);
                i += 1;
            }
            i += 1; // the closing fence, or past the end if the block never closed
            out.extend(code_block(&code, info.trim(), hl));
        } else if is_table_start(&lines, i) {
            let start = i;
            while i < lines.len() && lines[i].trim_start().starts_with('|') {
                i += 1;
            }
            out.extend(table(&lines[start..i], width, look));
        } else {
            out.push(text_line(lines[i], look));
            i += 1;
        }
    }
    out
}

// Plain text with the inline markers removed, for one-line summaries.
pub fn strip_inline(text: &str) -> String {
    text.replace("**", "").replace('`', "")
}

fn is_table_start(lines: &[&str], i: usize) -> bool {
    lines[i].trim_start().starts_with('|') && lines.get(i + 1).is_some_and(|l| is_separator(l))
}

fn is_separator(line: &str) -> bool {
    let t = line.trim();
    t.contains('-') && t.contains('|') && t.chars().all(|c| matches!(c, '|' | '-' | ':' | ' '))
}

fn split_cells(line: &str) -> Vec<String> {
    let mut cells = vec![String::new()];
    let mut chars = line.trim().chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' if chars.peek() == Some(&'|') => {
                chars.next();
                cells.last_mut().unwrap().push('|');
            }
            '|' => cells.push(String::new()),
            _ => cells.last_mut().unwrap().push(c),
        }
    }
    // A leading and trailing pipe produce empty edge cells that are not columns.
    if line.trim_start().starts_with('|') {
        cells.remove(0);
    }
    if line.trim_end().ends_with('|') && !line.trim_end().ends_with("\\|") {
        cells.pop();
    }
    cells.iter().map(|c| strip_inline(c.trim())).collect()
}

#[derive(Clone, Copy, PartialEq)]
pub enum Align {
    Left,
    Right,
    Center,
}

fn align_of(cell: &str) -> Align {
    match (cell.starts_with(':'), cell.ends_with(':')) {
        (true, true) => Align::Center,
        (false, true) => Align::Right,
        _ => Align::Left,
    }
}

fn table(rows: &[&str], width: usize, look: &Look) -> Vec<Line<'static>> {
    let header = split_cells(rows[0]);
    let aligns: Vec<Align> = split_cells(rows[1]).iter().map(|c| align_of(c)).collect();
    let grid: Vec<Vec<String>> = std::iter::once(header)
        .chain(rows[2..].iter().map(|r| split_cells(r)))
        .collect();
    grid_table(grid, &aligns, width, look)
}

// A header row plus body rows drawn as a box, shrunk and wrapped to fit `width`.
pub fn grid_table(
    mut grid: Vec<Vec<String>>,
    aligns: &[Align],
    width: usize,
    look: &Look,
) -> Vec<Line<'static>> {
    let columns = grid.iter().map(Vec::len).max().unwrap_or(0);
    for row in &mut grid {
        row.resize(columns, String::new());
    }

    let mut widths: Vec<usize> = (0..columns)
        .map(|c| grid.iter().map(|r| r[c].width()).max().unwrap_or(1).max(1))
        .collect();
    // Each column costs two padding spaces and a border; the table has one extra border.
    let budget = width.saturating_sub(3 * columns + 1);
    while widths.iter().sum::<usize>() > budget {
        let widest = (0..columns).max_by_key(|&c| widths[c]).unwrap_or(0);
        if widths[widest] <= MIN_COLUMN {
            break;
        }
        widths[widest] -= 1;
    }

    let wrapped: Vec<Vec<Vec<String>>> = grid
        .iter()
        .map(|row| {
            row.iter()
                .zip(&widths)
                .map(|(cell, &w)| wrap(cell, w))
                .collect()
        })
        .collect();
    // Rows that wrap need dividers, or their lines read as separate rows.
    let divide_rows = wrapped
        .iter()
        .any(|row| row.iter().any(|cell| cell.len() > 1));

    let dim = Style::new().add_modifier(Modifier::DIM);
    let border = |left: &str, mid: &str, right: &str| {
        let bars: Vec<String> = widths.iter().map(|w| "─".repeat(w + 2)).collect();
        Line::styled(format!("{left}{}{right}", bars.join(mid)), dim)
    };
    let heading = Style::new()
        .fg(look.theme.yellow.color())
        .add_modifier(Modifier::BOLD);

    let mut out = vec![border("┌", "┬", "┐")];
    for (r, row) in wrapped.iter().enumerate() {
        let height = row.iter().map(Vec::len).max().unwrap_or(1);
        for k in 0..height {
            let mut spans = vec![Span::styled("│", dim)];
            for (c, cell) in row.iter().enumerate() {
                let text = pad(
                    cell.get(k).map_or("", String::as_str),
                    widths[c],
                    aligns.get(c).copied().unwrap_or(Align::Left),
                );
                let style = if r == 0 { heading } else { Style::new() };
                spans.push(Span::styled(format!(" {text} "), style));
                spans.push(Span::styled("│", dim));
            }
            out.push(Line::from(spans));
        }
        if r == 0 || (divide_rows && r + 1 < wrapped.len()) {
            out.push(border("├", "┼", "┤"));
        }
    }
    out.push(border("└", "┴", "┘"));
    out
}

fn pad(text: &str, width: usize, align: Align) -> String {
    let extra = width.saturating_sub(text.width());
    match align {
        Align::Left => format!("{text}{}", " ".repeat(extra)),
        Align::Right => format!("{}{text}", " ".repeat(extra)),
        Align::Center => format!(
            "{}{text}{}",
            " ".repeat(extra / 2),
            " ".repeat(extra - extra / 2)
        ),
    }
}

// Greedy word wrap by display width; a word wider than the column is split.
fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut current = String::new();
    for word in text.split_whitespace() {
        let mut pieces = chunks(word, width);
        // Only the last piece can share a line with following words.
        let last = pieces.pop().unwrap_or_default();
        let fits = current.width() + 1 + last.width() <= width;
        if !pieces.is_empty() || (!current.is_empty() && !fits) {
            if !current.is_empty() {
                lines.push(std::mem::take(&mut current));
            }
            lines.append(&mut pieces);
            current = last;
        } else if current.is_empty() {
            current = last;
        } else {
            current.push(' ');
            current.push_str(&last);
        }
    }
    if !current.is_empty() || lines.is_empty() {
        lines.push(current);
    }
    lines
}

fn chunks(word: &str, width: usize) -> Vec<String> {
    let mut pieces = vec![String::new()];
    let mut used = 0;
    for c in word.chars() {
        let w = c.width().unwrap_or(0);
        if used + w > width && used > 0 {
            pieces.push(String::new());
            used = 0;
        }
        pieces.last_mut().unwrap().push(c);
        used += w;
    }
    pieces
}

fn code_block(code: &[&str], lang: &str, hl: &Highlighter) -> Vec<Line<'static>> {
    let syntax = (!lang.is_empty()).then(|| hl.by_token(lang)).flatten();
    match syntax {
        Some(syntax) => hl
            .lines(&(code.join("\n") + "\n"), syntax)
            .into_iter()
            .map(|mut line| {
                line.spans.insert(0, Span::raw("  "));
                line
            })
            .collect(),
        None => code.iter().map(|l| Line::raw(format!("  {l}"))).collect(),
    }
}

fn text_line(line: &str, look: &Look) -> Line<'static> {
    let trimmed = line.trim_start();
    let hashes = trimmed.chars().take_while(|c| *c == '#').count();
    if (1..=6).contains(&hashes) && trimmed[hashes..].starts_with(' ') {
        let style = Style::new()
            .fg(look.theme.yellow.color())
            .add_modifier(Modifier::BOLD);
        return Line::styled(strip_inline(trimmed[hashes..].trim()), style);
    }
    Line::from(inline(line, look))
}

fn inline(text: &str, look: &Look) -> Vec<Span<'static>> {
    let mut spans = Vec::new();
    let mut buf = String::new();
    let (mut bold, mut code) = (false, false);
    let flush = |buf: &mut String, bold: bool, code: bool, spans: &mut Vec<Span<'static>>| {
        if buf.is_empty() {
            return;
        }
        let mut style = Style::new();
        if bold {
            style = style.add_modifier(Modifier::BOLD);
        }
        if code {
            style = style.fg(look.theme.orange.color());
        }
        spans.push(Span::styled(std::mem::take(buf), style));
    };
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '`' {
            flush(&mut buf, bold, code, &mut spans);
            code = !code;
        } else if !code && c == '*' && chars.peek() == Some(&'*') {
            chars.next();
            flush(&mut buf, bold, code, &mut spans);
            bold = !bold;
        } else {
            buf.push(c);
        }
    }
    flush(&mut buf, bold, code, &mut spans);
    spans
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

    fn render_text(text: &str, width: usize) -> Vec<String> {
        let look = look();
        let hl = Highlighter::new(&look.theme);
        render(text, width, &hl, &look)
            .iter()
            .map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect())
            .collect()
    }

    #[test]
    fn draws_an_aligned_table() {
        let lines = render_text("| Name | Qty |\n|------|----:|\n| a | 1 |\n| bb | 22 |", 80);
        assert_eq!(lines[0], "┌──────┬─────┐");
        assert_eq!(lines[1], "│ Name │ Qty │");
        assert_eq!(lines[3], "│ a    │   1 │");
        assert_eq!(lines[4], "│ bb   │  22 │");
        assert_eq!(lines.last().unwrap(), "└──────┴─────┘");
    }

    #[test]
    fn narrow_tables_wrap_cells_to_fit() {
        let table = "| File | Change |\n|---|---|\n| src/checkout.ts | apply the discount to the subtotal before tax is added |";
        let lines = render_text(table, 40);
        assert!(
            lines.iter().all(|l| l.width() <= 40),
            "too wide: {lines:#?}"
        );
        assert!(lines.iter().any(|l| l.contains("subtotal")));
        assert!(lines.len() > 5, "cell should wrap onto several lines");
    }

    #[test]
    fn styles_inline_marks_and_headings() {
        let look = look();
        let spans = inline("a **bold** and `code`", &look);
        let texts: Vec<&str> = spans.iter().map(|s| s.content.as_ref()).collect();
        assert_eq!(texts, ["a ", "bold", " and ", "code"]);
        assert!(spans[1].style.add_modifier.contains(Modifier::BOLD));
        assert_eq!(render_text("## Title", 80), ["Title"]);
        assert_eq!(strip_inline("**Sitrep:** run `ls`"), "Sitrep: run ls");
    }

    #[test]
    fn fenced_code_keeps_its_lines_and_plain_text_passes_through() {
        let lines = render_text("before\n```rust\nlet a = 1;\nlet b = 2;\n```\nafter", 80);
        assert_eq!(lines, ["before", "  let a = 1;", "  let b = 2;", "after"]);
    }

    #[test]
    fn escaped_pipes_and_ragged_rows_do_not_break_the_table() {
        let lines = render_text("| a | b |\n|---|---|\n| x \\| y |\n", 80);
        assert!(lines.iter().any(|l| l.contains("x | y")));
        assert!(lines.iter().all(|l| l.width() == lines[0].width()));
    }
}
