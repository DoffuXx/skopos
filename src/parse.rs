use crate::{
    mask::{scrub, scrub_code},
    md::strip_inline,
};
use chrono::{DateTime, Utc};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
};

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Status {
    #[default]
    Running,
    Ok,
    Error,
}

// Tool calls are the core rows; narration and prompts give the session its story.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Kind {
    #[default]
    Tool,
    Narration,
    Prompt,
}

// One hunk of an Edit or Write: `lines` keep their ' ', '+' or '-' prefix.
#[derive(Clone, Debug, Default)]
pub struct Hunk {
    pub old_start: usize,
    pub new_start: usize,
    pub lines: Vec<String>,
}

#[derive(Debug)]
pub struct Decision {
    pub accepted: bool,
    pub by: String,
}

#[derive(Default)]
pub struct Meta {
    pub title: Option<String>,
    pub branch: Option<String>,
    pub model: Option<String>,
}

#[derive(Debug, Default)]
pub struct Call {
    pub kind: Kind,
    pub id: String,
    // The tool input exactly as sent, pretty-printed; `input` is the friendlier command text.
    pub raw_input: String,
    pub name: String,
    pub summary: String,
    pub input: String,
    pub output: String,
    pub status: Status,
    pub sidechain: bool,
    // Set for run_in_background commands: Claude Code streams their output to this file.
    pub live_path: Option<PathBuf>,
    // File extension of the call's target path (for Read), used to pick a highlighter.
    pub ext: Option<String>,
    pub stderr: String,
    pub interrupted: bool,
    // How `input` is highlighted: "sh" for commands, "sql" for a lone query, otherwise JSON.
    pub input_lang: &'static str,
    // Edit and Write results carry what changed; the one-line result text says nothing useful.
    pub patch: Vec<Hunk>,
    pub file_path: Option<String>,
    // Image results (screenshots) arrive as base64; only a label is kept, never the data.
    pub images: Vec<String>,
    pub decision: Option<Decision>,
    // Prompt rows carry how long the turn they started took.
    turn_ms: Option<i64>,
    start: Option<DateTime<Utc>>,
    end: Option<DateTime<Utc>>,
}

#[derive(Default)]
pub struct Calls {
    pub list: Vec<Call>,
    pub meta: Meta,
    by_id: HashMap<String, usize>,
    // Transcript lines can repeat; a uuid (plus block slot) marks what was already shown.
    seen: HashSet<String>,
}

impl Calls {
    pub fn feed(&mut self, line: &str) {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            return;
        };
        // api-request-blob lines replay the same blocks without timestamps; only real messages count.
        match v["type"].as_str() {
            Some("ai-title") => self.meta.title = v["aiTitle"].as_str().map(scrub),
            Some("system") => self.on_system(&v),
            Some("assistant" | "user") => self.on_message(&v),
            _ => {}
        }
    }

    fn on_system(&mut self, v: &Value) {
        if v["subtype"].as_str() != Some("turn_duration") {
            return;
        }
        let Some(ms) = v["durationMs"].as_i64() else {
            return;
        };
        // The duration belongs to the turn the latest prompt started.
        if let Some(prompt) = self.list.iter_mut().rev().find(|c| c.kind == Kind::Prompt) {
            prompt.turn_ms = Some(ms);
        }
    }

    fn on_message(&mut self, v: &Value) {
        let is_user = v["type"].as_str() == Some("user");
        if let Some(branch) = v["gitBranch"].as_str().filter(|b| !b.is_empty()) {
            self.meta.branch = Some(scrub(branch));
        }
        if let Some(model) = v["message"]["model"].as_str() {
            self.meta.model = Some(scrub(model));
        }
        let at = v["timestamp"]
            .as_str()
            .and_then(|t| DateTime::parse_from_rfc3339(t).ok())
            .map(|t| t.with_timezone(&Utc));
        let sidechain = v["isSidechain"].as_bool().unwrap_or(false);
        match &v["message"]["content"] {
            // Plain string content is a prompt; only human-typed ones count (subagent tasks are not).
            Value::String(text) => {
                if is_user && v["origin"]["kind"].as_str() == Some("human") {
                    self.add_say(v, Kind::Prompt, text, sidechain, "");
                }
            }
            Value::Array(content) => {
                let single = content
                    .iter()
                    .filter(|i| i["type"].as_str() == Some("tool_result"))
                    .count()
                    == 1;
                for (slot, item) in content.iter().enumerate() {
                    match item["type"].as_str() {
                        Some("tool_use") => self.add_use(item, at, sidechain),
                        Some("tool_result") => self.add_result(item, v, single, at),
                        Some("text") if !is_user => {
                            let text = item["text"].as_str().unwrap_or("");
                            self.add_say(v, Kind::Narration, text, sidechain, &slot.to_string());
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }

    fn add_say(&mut self, v: &Value, kind: Kind, text: &str, sidechain: bool, slot: &str) {
        if let Some(uuid) = v["uuid"].as_str()
            && !self.seen.insert(format!("{uuid}:{slot}"))
        {
            return;
        }
        let text = scrub(text.trim());
        if text.is_empty() {
            return;
        }
        let name = if kind == Kind::Prompt {
            "you"
        } else {
            "claude"
        };
        self.list.push(Call {
            kind,
            name: name.to_string(),
            summary: strip_inline(
                text.lines()
                    .next()
                    .unwrap_or("")
                    .trim_start_matches('#')
                    .trim(),
            ),
            output: text,
            status: Status::Ok,
            sidechain,
            ..Call::default()
        });
    }

    fn add_use(&mut self, item: &Value, at: Option<DateTime<Utc>>, sidechain: bool) {
        // The transcript can repeat a tool_use line; a second copy would never get its result.
        if item["id"]
            .as_str()
            .is_some_and(|id| self.by_id.contains_key(id))
        {
            return;
        }
        let name = item["name"].as_str().unwrap_or("?").to_string();
        let input = &item["input"];
        let sql = input
            .as_object()
            .filter(|o| o.len() == 1)
            .and_then(|o| o.get("query").or_else(|| o.get("sql")))
            .and_then(Value::as_str);
        let (input_text, input_lang) = match (input["command"].as_str(), sql) {
            (Some(cmd), _) => (cmd.to_string(), "sh"),
            (None, Some(query)) => (query.to_string(), "sql"),
            (None, None) => (
                serde_json::to_string_pretty(input).unwrap_or_default(),
                "json",
            ),
        };
        let summary = [
            "command",
            "file_path",
            "pattern",
            "path",
            "url",
            "description",
            "query",
            "sql",
            "function",
        ]
        .iter()
        .find_map(|k| input[*k].as_str())
        .unwrap_or("")
        .lines()
        .next()
        .unwrap_or("")
        .to_string();
        if let Some(id) = item["id"].as_str() {
            self.by_id.insert(id.to_string(), self.list.len());
        }
        self.list.push(Call {
            id: item["id"].as_str().unwrap_or("").to_string(),
            raw_input: scrub(&serde_json::to_string_pretty(input).unwrap_or_default()),
            name,
            summary: scrub(&summary),
            input: scrub(&input_text),
            input_lang,
            sidechain,
            ext: ext_of(input),
            file_path: input["file_path"].as_str().map(scrub),
            start: at,
            ..Call::default()
        });
    }

    fn add_result(&mut self, item: &Value, v: &Value, single: bool, at: Option<DateTime<Utc>>) {
        let Some(&i) = item["tool_use_id"]
            .as_str()
            .and_then(|id| self.by_id.get(id))
        else {
            return;
        };
        let call = &mut self.list[i];
        call.end = at;
        let raw = result_text(&item["content"]);
        call.live_path = live_path(&raw);
        call.output = scrub(&raw);
        call.status = if item["is_error"].as_bool().unwrap_or(false) {
            Status::Error
        } else {
            Status::Ok
        };
        // toolUseResult sits on the line, not the block, so it is only unambiguous with one result.
        if single {
            let result = &v["toolUseResult"];
            call.interrupted = result["interrupted"].as_bool().unwrap_or(false);
            call.patch = hunks(result);
            call.stderr = clean_stderr(result["stderr"].as_str().unwrap_or(""));
        }
        call.decision = decision(v);
        call.images = images(&item["content"]);
    }
}

impl Call {
    // Running calls count up to now; finished ones use the result's timestamp.
    pub fn elapsed_label(&self) -> String {
        match self.kind {
            Kind::Prompt => return self.turn_ms.map(fmt_ms).unwrap_or_default(),
            Kind::Narration => return String::new(),
            Kind::Tool => {}
        }
        let Some(start) = self.start else {
            return String::new();
        };
        let end = match (self.status, self.end) {
            (Status::Running, _) => Utc::now(),
            (_, Some(end)) => end,
            (_, None) => return String::new(),
        };
        fmt_ms((end - start).num_milliseconds())
    }

    // MCP tools arrive as mcp__server__tool; the list only needs the tool, the details name the server.
    pub fn display_name(&self) -> &str {
        match self.name.strip_prefix("mcp__") {
            Some(rest) => rest.split_once("__").map_or(rest, |(_, tool)| tool),
            None => &self.name,
        }
    }

    pub fn server(&self) -> Option<&str> {
        self.name
            .strip_prefix("mcp__")?
            .split_once("__")
            .map(|(server, _)| server)
    }

    pub fn started_label(&self) -> String {
        clock(self.start)
    }

    pub fn finished_label(&self) -> String {
        clock(self.end)
    }

    pub fn diff_stats(&self) -> (usize, usize) {
        let count = |prefix| {
            self.patch
                .iter()
                .flat_map(|h| &h.lines)
                .filter(|l| l.starts_with(prefix))
                .count()
        };
        (count('+'), count('-'))
    }

    pub fn blocked(&self) -> bool {
        self.decision.as_ref().is_some_and(|d| !d.accepted)
    }
}

fn hunks(result: &Value) -> Vec<Hunk> {
    if let Some(patch) = result["structuredPatch"]
        .as_array()
        .filter(|p| !p.is_empty())
    {
        return patch
            .iter()
            .map(|h| Hunk {
                old_start: h["oldStart"].as_u64().unwrap_or(1) as usize,
                new_start: h["newStart"].as_u64().unwrap_or(1) as usize,
                lines: h["lines"]
                    .as_array()
                    .map(|ls| {
                        ls.iter()
                            .filter_map(Value::as_str)
                            .map(scrub_code)
                            .collect()
                    })
                    .unwrap_or_default(),
            })
            .collect();
    }
    // A newly created file has no patch, only its content; show it as one all-added hunk.
    if result["type"].as_str() == Some("create")
        && let Some(content) = result["content"].as_str()
    {
        return vec![Hunk {
            old_start: 0,
            new_start: 1,
            lines: content
                .lines()
                .map(|l| format!("+{}", scrub_code(l)))
                .collect(),
        }];
    }
    Vec::new()
}

fn images(content: &Value) -> Vec<String> {
    let Some(parts) = content.as_array() else {
        return Vec::new();
    };
    parts
        .iter()
        .filter(|p| p["type"].as_str() == Some("image"))
        .map(|p| {
            let media = p["source"]["media_type"].as_str().unwrap_or("image");
            // Base64 carries 3 bytes in 4 characters.
            let bytes = p["source"]["data"].as_str().map_or(0, |d| {
                let padding = d.chars().rev().take_while(|c| *c == '=').count();
                (d.len() / 4 * 3).saturating_sub(padding)
            });
            format!("{media} · {}", human_bytes(bytes))
        })
        .collect()
}

fn human_bytes(n: usize) -> String {
    match n {
        0..1024 => format!("{n} B"),
        1024..1_048_576 => format!("{:.0} KB", n as f64 / 1024.0),
        _ => format!("{:.1} MB", n as f64 / 1_048_576.0),
    }
}

fn clock(at: Option<DateTime<Utc>>) -> String {
    at.map(|t| {
        t.with_timezone(&chrono::Local)
            .format("%H:%M:%S")
            .to_string()
    })
    .unwrap_or_default()
}

fn fmt_ms(ms: i64) -> String {
    let ms = ms.max(0);
    if ms < 60_000 {
        format!("{:.1}s", ms as f64 / 1000.0)
    } else {
        format!("{}m{:02}s", ms / 60_000, ms % 60_000 / 1000)
    }
}

// Claude Code appends "Shell cwd was reset" to stderr after most calls; that is harness noise, not output.
fn clean_stderr(stderr: &str) -> String {
    let kept: Vec<&str> = stderr
        .lines()
        .filter(|l| !l.starts_with("Shell cwd was reset"))
        .collect();
    scrub(kept.join("\n").trim())
}

fn decision(v: &Value) -> Option<Decision> {
    let d = &v["permissionDecision"];
    Some(Decision {
        accepted: d["decision"].as_str()? == "accept",
        by: d["reasonType"].as_str().unwrap_or("?").to_string(),
    })
}

fn ext_of(input: &Value) -> Option<String> {
    let path = input["file_path"]
        .as_str()
        .or_else(|| input["path"].as_str())?;
    Some(
        std::path::Path::new(path)
            .extension()?
            .to_str()?
            .to_string(),
    )
}

// Background results say "Output is being written to: <path>.output".
// The /tasks/ check keeps a crafted transcript from pointing the viewer at arbitrary files.
fn live_path(result: &str) -> Option<PathBuf> {
    let path = result
        .split("written to: ")
        .nth(1)?
        .split_whitespace()
        .next()?;
    // Some message variants end the sentence right after the path.
    let path = path.trim_end_matches(['.', ',']);
    (path.ends_with(".output") && path.contains("/tasks/")).then(|| PathBuf::from(path))
}

fn result_text(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|p| p["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const USE: &str = r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"ls -la\nfoo","description":"list"}}]}}"#;
    const RESULT: &str = r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"file token=hunter2","is_error":false}]}}"#;
    const ERROR: &str = r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":[{"type":"text","text":"boom"}],"is_error":true}]}}"#;

    #[test]
    fn pairs_use_with_result() {
        let mut c = Calls::default();
        c.feed(USE);
        assert_eq!(c.list[0].id, "t1");
        assert!(c.list[0].raw_input.contains("\"description\": \"list\""));
        assert_eq!(c.list[0].status, Status::Running);
        assert_eq!(c.list[0].summary, "ls -la");
        c.feed(RESULT);
        assert_eq!(c.list[0].status, Status::Ok);
        assert_eq!(c.list[0].output, "file [REDACTED]");
    }

    #[test]
    fn measures_duration_and_sidechain() {
        let mut c = Calls::default();
        c.feed(&USE.replacen("{\"type\":\"assistant\"", "{\"type\":\"assistant\",\"isSidechain\":true,\"timestamp\":\"2026-12-13T10:00:00.000Z\"", 1));
        c.feed(&RESULT.replacen(
            "{\"type\":\"user\"",
            "{\"type\":\"user\",\"timestamp\":\"2026-12-13T10:01:05.500Z\"",
            1,
        ));
        assert!(c.list[0].sidechain);
        assert_eq!(c.list[0].elapsed_label(), "1m05s");
    }

    #[test]
    fn skips_blob_copies_so_timestamps_survive() {
        let mut c = Calls::default();
        c.feed(&USE.replacen("\"assistant\"", "\"api-request-blob\"", 1));
        c.feed(&USE.replacen(
            "{\"type\":\"assistant\"",
            "{\"type\":\"assistant\",\"timestamp\":\"2026-12-13T10:00:00.000Z\"",
            1,
        ));
        c.feed(&RESULT.replacen(
            "{\"type\":\"user\"",
            "{\"type\":\"user\",\"timestamp\":\"2026-12-13T10:00:02.000Z\"",
            1,
        ));
        assert_eq!(c.list.len(), 1);
        assert_eq!(c.list[0].elapsed_label(), "2.0s");
    }

    #[test]
    fn detects_background_output_file() {
        let mut c = Calls::default();
        c.feed(USE);
        c.feed(&RESULT.replace(
            "file token=hunter2",
            "moved to the background. Output is being written to: /tmp/x/tasks/b1.output",
        ));
        assert_eq!(
            c.list[0].live_path.as_deref(),
            Some(std::path::Path::new("/tmp/x/tasks/b1.output"))
        );
        assert_eq!(live_path("written to: /etc/passwd"), None);
        assert_eq!(
            live_path(
                "ID: b1. Output is being written to: /tmp/x/tasks/b1.output. You will be notified"
            ),
            Some(PathBuf::from("/tmp/x/tasks/b1.output"))
        );
    }

    #[test]
    fn splits_stderr_and_records_permission() {
        let mut c = Calls::default();
        c.feed(USE);
        c.feed(
            r#"{"type":"user","permissionDecision":{"decision":"reject","source":"config","reasonType":"classifier"},"toolUseResult":{"stderr":"boom\nShell cwd was reset to /x","interrupted":true},"message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"denied","is_error":true}]}}"#,
        );
        let call = &c.list[0];
        assert_eq!(call.stderr, "boom");
        assert!(call.interrupted && call.blocked());
        assert_eq!(call.decision.as_ref().unwrap().by, "classifier");
    }

    #[test]
    fn builds_prompts_narration_and_header() {
        let mut c = Calls::default();
        let human = r#"{"type":"user","uuid":"u1","origin":{"kind":"human"},"gitBranch":"main","message":{"content":"fix the bug\nplease"}}"#;
        c.feed(human);
        c.feed(human); // repeated line
        c.feed(r#"{"type":"user","uuid":"u2","origin":{"kind":"agent"},"message":{"content":"subagent task"}}"#);
        c.feed(r#"{"type":"assistant","uuid":"a1","message":{"model":"m-1","content":[{"type":"text","text":"On it."}]}}"#);
        c.feed(r#"{"type":"system","subtype":"turn_duration","durationMs":83000}"#);
        c.feed(r#"{"type":"ai-title","aiTitle":"Fix bug"}"#);
        assert_eq!(c.list.len(), 2);
        assert_eq!(
            (c.list[0].kind, c.list[0].summary.as_str()),
            (Kind::Prompt, "fix the bug")
        );
        assert_eq!(c.list[0].elapsed_label(), "1m23s");
        assert_eq!(
            (c.list[1].kind, c.list[1].output.as_str()),
            (Kind::Narration, "On it.")
        );
        assert_eq!(c.meta.title.as_deref(), Some("Fix bug"));
        assert_eq!(c.meta.branch.as_deref(), Some("main"));
        assert_eq!(c.meta.model.as_deref(), Some("m-1"));
    }

    #[test]
    fn narration_summary_drops_markdown_marks() {
        let mut c = Calls::default();
        c.feed(r###"{"type":"assistant","uuid":"a9","message":{"content":[{"type":"text","text":"## **Sitrep:** run `ls`\n\n| a |"}]}}"###);
        assert_eq!(c.list[0].summary, "Sitrep: run ls");
        assert!(c.list[0].output.contains("| a |"));
    }

    #[test]
    fn mcp_tools_get_short_names_and_query_summaries() {
        let mut c = Calls::default();
        c.feed(r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"q1","name":"mcp__laravel-boost__database-query","input":{"query":"select 1"}}]}}"#);
        let call = &c.list[0];
        assert_eq!(call.display_name(), "database-query");
        assert_eq!(call.server(), Some("laravel-boost"));
        assert_eq!(call.summary, "select 1");
        assert_eq!(call.input_lang, "sql");
    }

    #[test]
    fn ignores_repeated_tool_use() {
        let mut c = Calls::default();
        c.feed(USE);
        c.feed(USE);
        c.feed(RESULT);
        assert_eq!(c.list.len(), 1);
        assert_eq!(c.list[0].status, Status::Ok);
    }

    #[test]
    fn marks_errors_and_ignores_junk() {
        let mut c = Calls::default();
        c.feed("not json");
        c.feed(r#"{"type":"user","message":{"content":"plain prompt"}}"#);
        c.feed(RESULT); // result with no matching use
        c.feed(USE);
        c.feed(ERROR);
        assert_eq!(c.list.len(), 1);
        assert_eq!(c.list[0].status, Status::Error);
        assert_eq!(c.list[0].output, "boom");
    }
}
