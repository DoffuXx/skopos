use crate::mask::scrub;
use std::{
    fs::{self, File},
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

// A big transcript is read in pieces so the screen can draw (and the keys work) while it loads.
const CHUNK: u64 = 8 * 1024 * 1024;

pub struct Tailer {
    path: PathBuf,
    offset: u64,
    // The file's size at the last poll.
    len: u64,
    partial: Vec<u8>,
    chunk: u64,
}

impl Tailer {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            offset: 0,
            len: 0,
            partial: Vec::new(),
            chunk: CHUNK,
        }
    }

    // Returns only complete lines, at most one chunk of the file per call; a half-written trailing line waits for
    // the next poll.
    pub fn poll(&mut self) -> std::io::Result<Vec<String>> {
        let mut file = File::open(&self.path)?;
        self.len = file.metadata()?.len();
        if self.len < self.offset {
            self.offset = 0;
            self.partial.clear();
        }
        file.seek(SeekFrom::Start(self.offset))?;
        let mut buf = Vec::new();
        file.take(self.chunk).read_to_end(&mut buf)?;
        self.offset += buf.len() as u64;
        self.partial.extend(buf);

        // One pass over the buffer and one drain at the end: draining per line would shift the rest each time.
        let mut lines = Vec::new();
        let mut start = 0;
        while let Some(rel) = self.partial[start..].iter().position(|&b| b == b'\n') {
            let end = start + rel;
            lines.push(String::from_utf8_lossy(&self.partial[start..end]).into_owned());
            start = end + 1;
        }
        self.partial.drain(..start);
        Ok(lines)
    }

    // How much of the file has been read, in percent, while there is more to read.
    pub fn progress(&self) -> Option<u64> {
        (self.len > self.offset).then(|| self.offset * 100 / self.len.max(1))
    }
}

pub struct LiveOutput {
    pub text: String,
    pub age: Option<Duration>,
}

// Last `max` bytes of a growing file; the cut-off first line is dropped so no half line shows.
pub fn read_tail(path: &Path, max: u64) -> std::io::Result<LiveOutput> {
    let mut file = File::open(path)?;
    let meta = file.metadata()?;
    let cut = meta.len() > max;
    if cut {
        file.seek(SeekFrom::Start(meta.len() - max))?;
    }
    let mut buf = Vec::new();
    file.read_to_end(&mut buf)?;
    let mut text = String::from_utf8_lossy(&buf).into_owned();
    if cut {
        text = text
            .split_once('\n')
            .map(|(_, rest)| rest.to_string())
            .unwrap_or_default();
    }
    let age = meta.modified().ok().and_then(|m| m.elapsed().ok());
    Ok(LiveOutput { text, age })
}

pub struct Session {
    pub path: PathBuf,
    pub modified: SystemTime,
}

// Every transcript under ~/.claude/projects, newest first. Subagent logs sit a level deeper and are skipped.
pub fn sessions() -> Vec<Session> {
    let Some(home) = std::env::var_os("HOME") else {
        return Vec::new();
    };
    let root = PathBuf::from(home).join(".claude/projects");
    let mut found = Vec::new();
    for project in fs::read_dir(root).into_iter().flatten().flatten() {
        for file in fs::read_dir(project.path()).into_iter().flatten().flatten() {
            let path = file.path();
            if path.extension().is_none_or(|e| e != "jsonl") {
                continue;
            }
            let Ok(modified) = file.metadata().and_then(|m| m.modified()) else {
                continue;
            };
            found.push(Session { path, modified });
        }
    }
    found.sort_by_key(|s| std::cmp::Reverse(s.modified));
    found
}

pub fn newest_session() -> Option<PathBuf> {
    sessions().into_iter().next().map(|s| s.path)
}

pub struct Summary {
    pub project: String,
    pub label: String,
}

// Titles and the first prompt live near the ends of a transcript, so only those are read; a multi-MB log stays cheap.
const DESCRIBE_BYTES: u64 = 128 * 1024;
// A single line this long is a huge tool result, never a title or a prompt.
const MAX_SCANNED_LINE: usize = 100_000;

pub fn describe(path: &Path) -> Summary {
    let (mut cwd, mut prompt, mut title) = (None, None, None);
    for text in [read_edge(path, false), read_edge(path, true)] {
        for line in text.lines() {
            let is_title = line.contains("ai-title");
            if line.len() > MAX_SCANNED_LINE || !(is_title || cwd.is_none() || prompt.is_none()) {
                continue;
            }
            let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
                continue;
            };
            if is_title {
                title = v["aiTitle"].as_str().map(scrub).or(title);
                continue;
            }
            if cwd.is_none() {
                cwd = v["cwd"].as_str().map(str::to_string);
            }
            if prompt.is_none() && v["type"] == "user" && v["isMeta"] != true {
                prompt = first_prompt(&v);
            }
        }
    }
    let project = cwd
        .as_deref()
        .and_then(|c| Path::new(c).file_name())
        .or_else(|| path.parent().and_then(Path::file_name))
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    Summary {
        project,
        label: title
            .or(prompt)
            .unwrap_or_else(|| "(no messages)".to_string()),
    }
}

// The user's own words; harness injections ("<command-name>", "<system-reminder>") start with "<".
fn first_prompt(v: &serde_json::Value) -> Option<String> {
    let content = &v["message"]["content"];
    let text = match content {
        serde_json::Value::String(s) => s.as_str(),
        serde_json::Value::Array(items) => items
            .iter()
            .find(|i| i["type"] == "text")
            .and_then(|i| i["text"].as_str())?,
        _ => return None,
    };
    let line = text.trim().lines().next()?.trim();
    (!line.is_empty() && !line.starts_with('<')).then(|| scrub(line))
}

// First or last DESCRIBE_BYTES of a file; the cut edge is a partial line, which fails to parse and is skipped.
fn read_edge(path: &Path, end: bool) -> String {
    let Ok(mut file) = File::open(path) else {
        return String::new();
    };
    let len = file.metadata().map(|m| m.len()).unwrap_or(0);
    if end && len > DESCRIBE_BYTES && file.seek(SeekFrom::Start(len - DESCRIBE_BYTES)).is_err() {
        return String::new();
    }
    let mut buf = Vec::new();
    let _ = file.take(DESCRIBE_BYTES).read_to_end(&mut buf);
    String::from_utf8_lossy(&buf).into_owned()
}

#[cfg(test)]
mod tests {
    use super::{Tailer, describe, read_tail};
    use std::{fs::OpenOptions, io::Write};

    #[test]
    fn a_big_file_is_read_in_chunks_and_every_line_arrives_once_whole() {
        let path =
            std::env::temp_dir().join(format!("ai-watch-chunks-{}.jsonl", std::process::id()));
        let text: String = (0..50).map(|i| format!("line number {i}\n")).collect();
        std::fs::write(&path, format!("{text}half")).unwrap();
        let mut tailer = Tailer::new(path.clone());
        tailer.chunk = 64;
        let mut seen = Vec::new();
        let mut polls = 0;
        loop {
            seen.extend(tailer.poll().unwrap());
            polls += 1;
            if tailer.progress().is_none() {
                break;
            }
            assert!(polls < 1000);
        }
        assert!(polls > 5, "{polls} polls");
        assert_eq!(seen.len(), 50);
        assert_eq!(seen[49], "line number 49");
        // The unfinished last line waits until it is completed.
        std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap()
            .write_all(b" done\n")
            .unwrap();
        assert_eq!(tailer.poll().unwrap(), ["half done"]);
        std::fs::remove_file(path).ok();
    }

    #[test]
    fn read_tail_drops_partial_first_line() {
        let path = std::env::temp_dir().join(format!("ai-watch-tail-{}.out", std::process::id()));
        std::fs::write(&path, "aaaa\nbbbb\ncccc\n").unwrap();
        assert_eq!(read_tail(&path, 7).unwrap().text, "cccc\n");
        assert_eq!(read_tail(&path, 100).unwrap().text, "aaaa\nbbbb\ncccc\n");
        std::fs::remove_file(path).ok();
    }

    #[test]
    fn describes_a_session_by_its_title_or_first_prompt() {
        let dir = std::env::temp_dir().join(format!("skopos-describe-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("s.jsonl");
        let user = |text: &str| {
            format!(r#"{{"type":"user","cwd":"/work/shop","message":{{"content":"{text}"}}}}"#)
        };
        std::fs::write(
            &path,
            [
                user("<command-name>/clear</command-name>"),
                user("fix the cart"),
            ]
            .join("\n"),
        )
        .unwrap();
        let summary = describe(&path);
        assert_eq!(
            (summary.project.as_str(), summary.label.as_str()),
            ("shop", "fix the cart")
        );
        let titled = format!(
            "{}\n{}",
            std::fs::read_to_string(&path).unwrap(),
            r#"{"type":"ai-title","aiTitle":"Cart fix"}"#
        );
        std::fs::write(&path, titled).unwrap();
        assert_eq!(describe(&path).label, "Cart fix");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn yields_only_complete_lines() {
        let path = std::env::temp_dir().join(format!("ai-watch-test-{}.jsonl", std::process::id()));
        std::fs::write(&path, "a\nb").unwrap();
        let mut t = Tailer::new(path.clone());
        assert_eq!(t.poll().unwrap(), vec!["a"]);
        OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap()
            .write_all(b"c\nd\n")
            .unwrap();
        assert_eq!(t.poll().unwrap(), vec!["bc", "d"]);
        std::fs::remove_file(path).ok();
    }
}
