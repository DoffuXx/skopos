use crate::{parse::AgentMeta, tail::Tailer};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

// Looking for new subagent files is a directory listing; once a second is plenty.
const SCAN_EVERY: Duration = Duration::from_secs(1);

// Claude Code writes each subagent's calls to <session>/subagents/agent-<id>.jsonl, with an agent-<id>.meta.json
// beside it, instead of into the main transcript. This follows all of them.
pub struct AgentFiles {
    dir: PathBuf,
    tailers: HashMap<String, Tailer>,
    // Agents whose meta file says finished: it is not read again.
    finished: HashSet<String>,
    last_scan: Option<Instant>,
}

pub struct Update {
    // Every agent whose meta file is new or may still change, so a finished flag is noticed.
    pub agents: Vec<(String, AgentMeta)>,
    pub lines: Vec<String>,
}

impl AgentFiles {
    pub fn new(session: &Path) -> Self {
        Self {
            dir: session.with_extension("").join("subagents"),
            tailers: HashMap::new(),
            finished: HashSet::new(),
            last_scan: None,
        }
    }

    pub fn poll(&mut self) -> Update {
        let mut update = Update {
            agents: Vec::new(),
            lines: Vec::new(),
        };
        if self.last_scan.is_none_or(|t| t.elapsed() >= SCAN_EVERY) {
            self.last_scan = Some(Instant::now());
            for entry in std::fs::read_dir(&self.dir).into_iter().flatten().flatten() {
                let path = entry.path();
                let Some(id) = agent_id(&path) else {
                    continue;
                };
                if self.finished.contains(&id) {
                    continue;
                }
                let text =
                    std::fs::read_to_string(path.with_extension("meta.json")).unwrap_or_default();
                let meta = AgentMeta::from_json(&text);
                if meta.finished == Some(true) {
                    self.finished.insert(id.clone());
                }
                update.agents.push((id.clone(), meta));
                self.tailers.entry(id).or_insert_with(|| Tailer::new(path));
            }
        }
        for tailer in self.tailers.values_mut() {
            if let Ok(lines) = tailer.poll() {
                update.lines.extend(lines);
            }
        }
        update
    }
}

// "agent-a2401339e0506df61.jsonl" -> "a2401339e0506df61"
fn agent_id(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_str()?;
    name.strip_prefix("agent-")?
        .strip_suffix(".jsonl")
        .map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_each_agent_file_and_reads_its_meta() {
        let dir = std::env::temp_dir().join(format!("skopos-agents-{}", std::process::id()));
        let subagents = dir.join("sess").join("subagents");
        std::fs::create_dir_all(&subagents).unwrap();
        std::fs::write(subagents.join("agent-abc.jsonl"), "one\ntwo\n").unwrap();
        std::fs::write(
            subagents.join("agent-abc.meta.json"),
            r#"{"toolUseId":"toolu_1","description":"look around"}"#,
        )
        .unwrap();
        std::fs::write(subagents.join("agent-abc.forked-skill.json"), "{}").unwrap();
        let mut files = AgentFiles::new(&dir.join("sess.jsonl"));
        let first = files.poll();
        assert_eq!(first.agents.len(), 1);
        let (id, meta) = &first.agents[0];
        assert_eq!(
            (id.as_str(), meta.tool_use_id.as_deref()),
            ("abc", Some("toolu_1"))
        );
        assert_eq!(first.lines, ["one", "two"]);
        // A second poll sees no new lines. The agent is not marked finished, so its meta is read again; once the
        // file says finished it is reported one last time and then left alone.
        assert!(files.poll().lines.is_empty());
        std::fs::write(
            subagents.join("agent-abc.meta.json"),
            r#"{"toolUseId":"toolu_1","finished":true}"#,
        )
        .unwrap();
        files.last_scan = None;
        let done = files.poll();
        assert_eq!(done.agents.len(), 1);
        assert_eq!(done.agents[0].1.finished, Some(true));
        files.last_scan = None;
        assert!(files.poll().agents.is_empty());
        use std::io::Write;
        std::fs::OpenOptions::new()
            .append(true)
            .open(subagents.join("agent-abc.jsonl"))
            .unwrap()
            .write_all(b"three\n")
            .unwrap();
        assert_eq!(files.poll().lines, ["three"]);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_session_without_subagents_is_quietly_empty() {
        let mut files = AgentFiles::new(Path::new("/no/such/session.jsonl"));
        let update = files.poll();
        assert!(update.agents.is_empty() && update.lines.is_empty());
    }
}
