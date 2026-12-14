use regex::Regex;
use std::sync::OnceLock;

// ---- shell commands: one stage per line ----

struct Piece {
    // The operator in front of this stage; empty for the first.
    op: &'static str,
    text: String,
}

// Splits a one-line shell command at its top-level | || |& && ; and gives up (None) on anything it cannot read
// with confidence: heredocs, multi-line scripts, unbalanced quotes or brackets.
fn parse(cmd: &str) -> Option<Vec<Piece>> {
    if cmd.contains('\n') {
        return None;
    }
    let chars: Vec<char> = cmd.chars().collect();
    let mut pieces: Vec<Piece> = Vec::new();
    let (mut op, mut current) = ("", String::new());
    let (mut single, mut double, mut tick) = (false, false, false);
    let mut depth = 0usize;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        if single {
            single = c != '\'';
        } else if double {
            if c == '\\' {
                current.push(c);
                i += 1;
                current.extend(chars.get(i));
                i += 1;
                continue;
            }
            double = c != '"';
        } else {
            match c {
                '\\' => {
                    current.push(c);
                    i += 1;
                    current.extend(chars.get(i));
                    i += 1;
                    continue;
                }
                '\'' => single = true,
                '"' => double = true,
                '`' => tick = !tick,
                '(' | '{' | '[' => depth += 1,
                ')' | '}' | ']' => depth = depth.saturating_sub(1),
                '<' if next == Some('<') => return None,
                // A comment runs to the end of the line and may hold quotes or operators.
                '#' if current.chars().last().is_none_or(char::is_whitespace) => {
                    current.extend(&chars[i..]);
                    break;
                }
                '|' | '&' | ';' if depth == 0 && !tick => {
                    let found: Option<(&'static str, usize)> = match (c, next) {
                        ('|', Some('|')) => Some(("||", 2)),
                        ('|', Some('&')) => Some(("|&", 2)),
                        ('|', _) => Some(("|", 1)),
                        ('&', Some('&')) => Some(("&&", 2)),
                        (';', Some(';')) | ('&', _) => None,
                        (';', _) => Some((";", 1)),
                        _ => None,
                    };
                    if let Some((found, len)) = found {
                        let text = current.trim().to_string();
                        if text.is_empty() {
                            return None;
                        }
                        pieces.push(Piece { op, text });
                        (op, current) = (found, String::new());
                        i += len;
                        continue;
                    }
                }
                _ => {}
            }
        }
        current.push(c);
        i += 1;
    }
    if single || double || tick || depth > 0 {
        return None;
    }
    let text = current.trim().to_string();
    if text.is_empty() {
        // "a; b;" may end on its separator; "a |" or "a &&" is not a command we understand.
        if op != ";" {
            return None;
        }
    } else {
        pieces.push(Piece { op, text });
    }
    (pieces.len() > 1).then_some(pieces)
}

// A pipeline or && chain reads best top to bottom, but a short one-liner is better left alone.
pub fn format_command(cmd: &str, width: usize) -> Option<String> {
    let pieces = parse(cmd)?;
    if pieces.len() < 3 && cmd.chars().count() + 2 <= width {
        return None;
    }
    let mut lines: Vec<String> = Vec::new();
    // Pipe stages sit two columns in from the command they feed.
    let mut pipe_indent = 2;
    for piece in pieces {
        match piece.op {
            "" | ";" => {
                pipe_indent = 2;
                lines.push(piece.text);
            }
            "&&" | "||" => {
                pipe_indent = piece.op.len() + 1 + 2;
                lines.push(format!("{} {}", piece.op, piece.text));
            }
            pipe => lines.push(format!("{:pipe_indent$}{pipe} {}", "", piece.text)),
        }
    }
    Some(lines.join("\n"))
}

// ---- column-aligned output: ps, docker ps, kubectl get ----

pub struct ColumnTable {
    pub grid: Vec<Vec<String>>,
    pub right: Vec<bool>,
    pub more: usize,
}

// Output that is a header over aligned columns reads better as a table. Only when every line fits the same
// columns, so ordinary text is never reshaped.
pub fn column_table(text: &str, max_rows: usize, max_cols: usize) -> Option<ColumnTable> {
    let total = text.lines().count();
    let lines: Vec<&str> = text.lines().take(max_rows + 1).collect();
    if lines.len() < 3 || lines.iter().any(|l| l.trim().is_empty()) {
        return None;
    }
    let grid = by_position(&lines, max_cols).or_else(|| by_words(&lines, max_cols))?;
    let right = (0..grid[0].len())
        .map(|k| {
            let cells: Vec<&String> = grid[1..]
                .iter()
                .map(|r| &r[k])
                .filter(|c| !c.is_empty())
                .collect();
            !cells.is_empty() && cells.iter().all(|c| numeric(c))
        })
        .collect();
    Some(ColumnTable {
        grid,
        right,
        more: total - lines.len(),
    })
}

fn numeric(cell: &str) -> bool {
    cell.trim_end_matches('%').parse::<f64>().is_ok()
}

// docker ps and kubectl pad their columns with 2+ spaces, so the header says where each column starts.
// A row may leave a cell empty (no PORTS), which is why this reads positions instead of splitting on spaces.
fn by_position(lines: &[&str], max_cols: usize) -> Option<Vec<Vec<String>>> {
    // Positions count characters, not bytes: docker ps cuts long commands with a "…".
    let header: Vec<char> = lines[0].chars().collect();
    let starts: Vec<usize> = (0..header.len())
        .filter(|&i| {
            header[i] != ' ' && (i == 0 || (i >= 2 && header[i - 1] == ' ' && header[i - 2] == ' '))
        })
        .collect();
    if starts.len() < 3 || starts.len() > max_cols || starts[0] != 0 {
        return None;
    }
    let mut grid = Vec::with_capacity(lines.len());
    for line in lines {
        let chars: Vec<char> = line.chars().collect();
        // A value running across a column boundary means the columns are not what the header claims.
        if starts[1..]
            .iter()
            .any(|&s| chars.len() > s && chars[s - 1] != ' ')
        {
            return None;
        }
        let cell = |k: usize| {
            let from = starts[k].min(chars.len());
            let to = starts
                .get(k + 1)
                .map_or(chars.len(), |&s| s.min(chars.len()));
            chars[from..to]
                .iter()
                .collect::<String>()
                .trim()
                .to_string()
        };
        grid.push((0..starts.len()).map(cell).collect());
    }
    Some(grid)
}

// ps aux and top use single spaces and an ALL-CAPS header; the last column takes whatever is left (the command).
fn by_words(lines: &[&str], max_cols: usize) -> Option<Vec<Vec<String>>> {
    static CAPS: OnceLock<Regex> = OnceLock::new();
    let caps = CAPS.get_or_init(|| Regex::new(r"^[A-Z%][A-Z0-9%_/#-]*$").unwrap());
    let header: Vec<&str> = lines[0].split_whitespace().collect();
    let n = header.len();
    // Four or more all-caps words: fewer is too easily an ordinary line of text.
    if !(4..=max_cols).contains(&n) || !header.iter().all(|h| caps.is_match(h)) {
        return None;
    }
    let mut grid = vec![header.iter().map(|h| h.to_string()).collect::<Vec<_>>()];
    for line in &lines[1..] {
        let words: Vec<&str> = line.split_whitespace().collect();
        if words.len() < n {
            return None;
        }
        let mut row: Vec<String> = words[..n - 1].iter().map(|w| w.to_string()).collect();
        row.push(words[n - 1..].join(" "));
        grid.push(row);
    }
    Some(grid)
}

// ---- CI logs ----

pub enum Ci {
    // A new job/step, taken from the prefix `gh run view --log` puts in front of every line.
    Step(String),
    Group(String),
    Command(String),
    Error(String),
    Warning(String),
    Plain { text: String, indented: bool },
}

const MAX_CI_PREFIX: usize = 100;
// Enough lines to tell a CI log from ordinary output.
const CI_SAMPLE: usize = 30;

fn timestamp_line() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"^(?P<prefix>.*?)\s?\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d+)?Z(?:\s(?P<msg>.*))?$",
        )
        .unwrap()
    })
}

// A GitHub Actions log: lines stamped with a UTC time and workflow commands like ##[group] and ##[error].
// The stamps are noise to a reader, and the markers say where steps and failures are.
pub fn ci_log(text: &str) -> Option<Vec<Ci>> {
    let re = timestamp_line();
    let stamped = |line: &str| {
        let line = line.trim_start_matches('\u{feff}');
        line.starts_with("##[")
            || re
                .captures(line)
                .is_some_and(|c| c["prefix"].len() <= MAX_CI_PREFIX)
    };
    let sample: Vec<&str> = text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .take(CI_SAMPLE)
        .collect();
    if sample.len() < 3 || sample.iter().filter(|l| stamped(l)).count() * 10 < sample.len() * 7 {
        return None;
    }
    let mut out = Vec::new();
    let (mut last_step, mut in_group) = (String::new(), false);
    for raw in text.lines() {
        let raw = raw.trim_start_matches('\u{feff}');
        let (step, msg) = match re.captures(raw) {
            Some(c) if c["prefix"].len() <= MAX_CI_PREFIX => (
                c["prefix"].trim().to_string(),
                c.name("msg").map_or("", |m| m.as_str()),
            ),
            _ => (String::new(), raw),
        };
        if !step.is_empty() && step != last_step {
            out.push(Ci::Step(step.clone()));
            (last_step, in_group) = (step, false);
        }
        if let Some(name) = msg.strip_prefix("##[group]") {
            out.push(Ci::Group(name.to_string()));
            in_group = true;
        } else if msg.starts_with("##[endgroup]") {
            in_group = false;
        } else if msg.starts_with("##[debug]") {
            continue;
        } else if let Some(text) = msg.strip_prefix("##[error]") {
            out.push(Ci::Error(text.to_string()));
        } else if let Some(text) = msg.strip_prefix("##[warning]") {
            out.push(Ci::Warning(text.to_string()));
        } else if let Some(text) = msg.strip_prefix("##[command]") {
            out.push(Ci::Command(text.to_string()));
        } else {
            out.push(Ci::Plain {
                text: msg.to_string(),
                indented: in_group,
            });
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cmd(c: &str) -> Option<String> {
        format_command(c, 40)
    }

    #[test]
    fn pipelines_and_chains_split_one_stage_per_line() {
        assert_eq!(
            cmd("cat access.log | grep 500 | sort | uniq -c").unwrap(),
            "cat access.log\n  | grep 500\n  | sort\n  | uniq -c"
        );
        assert_eq!(
            cmd("cd app && npm ci && npm test | tail -n 5").unwrap(),
            "cd app\n&& npm ci\n&& npm test\n     | tail -n 5"
        );
        assert_eq!(
            cmd("make 2>&1 | tee out.log || echo failed").unwrap(),
            "make 2>&1\n  | tee out.log\n|| echo failed"
        );
    }

    #[test]
    fn short_commands_and_anything_unclear_stay_as_written() {
        assert_eq!(cmd("ls | wc -l"), None);
        assert_eq!(format_command("ls | wc -l", 5).unwrap(), "ls\n  | wc -l");
        for unclear in [
            "cat <<EOF | grep x",
            "run | ",
            "echo 'open | quote | here | x",
            "line one\nline two | x | y | z",
        ] {
            assert_eq!(cmd(unclear), None, "{unclear:?}");
        }
        // Operators inside quotes, $(...), backticks, ${...} and [[ ]] are not stage boundaries.
        assert_eq!(
            cmd("echo \"a && b\"; echo $(a | b); echo `a | b`; echo ${x:-a|b}; [[ a || b ]]")
                .unwrap(),
            "echo \"a && b\"\necho $(a | b)\necho `a | b`\necho ${x:-a|b}\n[[ a || b ]]"
        );
        assert_eq!(
            cmd("echo 'a | b' | cat | sort | uniq -c").unwrap(),
            "echo 'a | b'\n  | cat\n  | sort\n  | uniq -c"
        );
        assert_eq!(cmd("sleep 1 &"), None);
        assert_eq!(cmd("a; b; c").unwrap(), "a\nb\nc");
    }

    #[test]
    fn docker_style_columns_become_a_table_even_with_empty_cells() {
        let out = "CONTAINER ID   IMAGE     STATUS         PORTS\nabc123         nginx     Up 2 hours     80/tcp\ndef456         redis     Up 3 minutes   \n";
        let t = column_table(out, 200, 12).unwrap();
        assert_eq!(t.grid[0], ["CONTAINER ID", "IMAGE", "STATUS", "PORTS"]);
        assert_eq!(t.grid[2], ["def456", "redis", "Up 3 minutes", ""]);
    }

    #[test]
    fn truncated_commands_with_an_ellipsis_still_line_up() {
        let out = "CONTAINER ID   COMMAND                  STATUS\nabc123         \"/docker-entrypoint.…\"   Up 2 hours\ndef456         \"redis-server\"           Up 3 minutes\n";
        let t = column_table(out, 200, 12).unwrap();
        assert_eq!(
            t.grid[1],
            ["abc123", "\"/docker-entrypoint.…\"", "Up 2 hours"]
        );
    }

    #[test]
    fn ps_style_output_keeps_the_command_in_one_column_and_numbers_right() {
        let out = "USER PID %CPU COMMAND\nroot 1 0.0 /sbin/init splash\nali 42 12.5 node server.js --port 80\n";
        let t = column_table(out, 200, 12).unwrap();
        assert_eq!(t.grid[2], ["ali", "42", "12.5", "node server.js --port 80"]);
        assert_eq!(t.right, [false, true, true, false]);
    }

    #[test]
    fn ordinary_text_is_not_reshaped() {
        assert!(column_table("hello world\nthis is a log\nof ordinary lines\n", 200, 12).is_none());
        assert!(column_table("a  b  c\nonly one row\n", 200, 12).is_none());
        // A value crossing a column boundary is not a table.
        assert!(
            column_table(
                "NAME   AGE   TAG\nalpha beta gamma delta\nx      1     y\n",
                200,
                12
            )
            .is_none()
        );
    }

    #[test]
    fn github_actions_logs_lose_stamps_and_gain_structure() {
        let log = "\u{feff}2026-12-14T11:16:00.1234567Z ##[group]Run npm test\n\
                   2026-12-14T11:16:00.2000000Z npm test\n\
                   2026-12-14T11:16:01.0000000Z ##[endgroup]\n\
                   2026-12-14T11:16:02.0000000Z done\n\
                   2026-12-14T11:16:03.0000000Z ##[error]Process completed with exit code 1.\n";
        let items = ci_log(log).unwrap();
        assert!(matches!(&items[0], Ci::Group(g) if g == "Run npm test"));
        assert!(matches!(&items[1], Ci::Plain { text, indented: true } if text == "npm test"));
        assert!(matches!(&items[2], Ci::Plain { text, indented: false } if text == "done"));
        assert!(matches!(&items[3], Ci::Error(e) if e == "Process completed with exit code 1."));
    }

    #[test]
    fn gh_run_view_prefixes_become_step_headers() {
        let log = "build Set up job 2026-12-14T11:16:00.1Z Current runner version\n\
                   build Set up job 2026-12-14T11:16:00.2Z Runner Image\n\
                   build Run tests 2026-12-14T11:16:01.0Z ##[warning]slow test\n";
        let items = ci_log(log).unwrap();
        let steps: Vec<&str> = items
            .iter()
            .filter_map(|i| {
                if let Ci::Step(s) = i {
                    Some(s.as_str())
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(steps, ["build Set up job", "build Run tests"]);
        assert!(matches!(items.last(), Some(Ci::Warning(w)) if w == "slow test"));
    }

    #[test]
    fn ordinary_output_is_not_a_ci_log() {
        assert!(ci_log("one\ntwo\nthree\nfour\n").is_none());
        assert!(ci_log("Built at 2026-12-14T11:16:00Z\nok\nok\nok\n").is_none());
    }
}
