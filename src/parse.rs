use crate::mask::scrub;
use chrono::{DateTime, Utc};
use serde_json::Value;
use std::{collections::HashMap, path::PathBuf};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Status {
    Running,
    Ok,
    Error,
}

#[derive(Debug)]
pub struct Call {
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
    start: Option<DateTime<Utc>>,
    end: Option<DateTime<Utc>>,
}

#[derive(Default)]
pub struct Calls {
    pub list: Vec<Call>,
    by_id: HashMap<String, usize>,
}

impl Calls {
    pub fn feed(&mut self, line: &str) {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            return;
        };
        // api-request-blob lines replay the same blocks without timestamps; only real messages count.
        if !matches!(v["type"].as_str(), Some("assistant" | "user")) {
            return;
        }
        // User prompts have string content; only tool blocks live in arrays.
        let Some(content) = v["message"]["content"].as_array() else {
            return;
        };
        let at = v["timestamp"]
            .as_str()
            .and_then(|t| DateTime::parse_from_rfc3339(t).ok())
            .map(|t| t.with_timezone(&Utc));
        let sidechain = v["isSidechain"].as_bool().unwrap_or(false);
        for item in content {
            match item["type"].as_str() {
                Some("tool_use") => self.add_use(item, at, sidechain),
                Some("tool_result") => self.add_result(item, at),
                _ => {}
            }
        }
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
        let input_text = match input["command"].as_str() {
            Some(cmd) => cmd.to_string(),
            None => serde_json::to_string_pretty(input).unwrap_or_default(),
        };
        let summary = [
            "command",
            "file_path",
            "pattern",
            "path",
            "url",
            "description",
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
            name,
            summary: scrub(&summary),
            input: scrub(&input_text),
            output: String::new(),
            status: Status::Running,
            sidechain,
            live_path: None,
            ext: ext_of(input),
            start: at,
            end: None,
        });
    }

    fn add_result(&mut self, item: &Value, at: Option<DateTime<Utc>>) {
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
    }
}

impl Call {
    // Running calls count up to now; finished ones use the result's timestamp.
    pub fn elapsed_label(&self) -> String {
        let Some(start) = self.start else {
            return String::new();
        };
        let end = match (self.status, self.end) {
            (Status::Running, _) => Utc::now(),
            (_, Some(end)) => end,
            (_, None) => return String::new(),
        };
        let ms = (end - start).num_milliseconds().max(0);
        if ms < 60_000 {
            format!("{:.1}s", ms as f64 / 1000.0)
        } else {
            format!("{}m{:02}s", ms / 60_000, ms % 60_000 / 1000)
        }
    }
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
