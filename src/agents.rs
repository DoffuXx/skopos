use crate::{parse::AgentMeta, tail::Tailer};
use std::{
    collections::HashMap,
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
    last_scan: Option<Instant>,
}

pub struct Update {
    pub new_agents: Vec<(String, AgentMeta)>,
    pub lines: Vec<String>,
}

impl AgentFiles {
    pub fn new(session: &Path) -> Self {
        Self {
            dir: session.with_extension("").join("subagents"),
            tailers: HashMap::new(),
            last_scan: None,
        }
    }

    pub fn poll(&mut self) -> Update {
        let mut update = Update {
            new_agents: Vec::new(),
            lines: Vec::new(),
        };
        if self.last_scan.is_none_or(|t| t.elapsed() >= SCAN_EVERY) {
            self.last_scan = Some(Instant::now());
            for entry in std::fs::read_dir(&self.dir).into_iter().flatten().flatten() {
                let path = entry.path();
                let Some(id) = agent_id(&path) else {
                    continue;
                };
                if self.tailers.contains_key(&id) {
                    continue;
                }
                let meta =
                    std::fs::read_to_string(path.with_extension("meta.json")).unwrap_or_default();
                update
                    .new_agents
                    .push((id.clone(), AgentMeta::from_json(&meta)));
                self.tailers.insert(id, Tailer::new(path));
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
        assert_eq!(first.new_agents.len(), 1);
        let (id, meta) = &first.new_agents[0];
        assert_eq!(
            (
                id.as_str(),
                meta.tool_use_id.as_deref(),
                meta.description.as_str()
            ),
            ("abc", Some("toolu_1"), "look around")
        );
        assert_eq!(first.lines, ["one", "two"]);
        // A second poll sees nothing new, then only what was appended.
        assert!(files.poll().lines.is_empty());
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
        assert!(update.new_agents.is_empty() && update.lines.is_empty());
    }
}
