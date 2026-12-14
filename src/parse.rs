use crate::{
    cost::{Tokens, Usage},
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

// What a subagent's .meta.json says about it. Foreground agents name the tool call that started them.
#[derive(Clone, Debug, Default)]
pub struct AgentMeta {
    pub tool_use_id: Option<String>,
    pub description: String,
    // "general-purpose", "web-fetch", ...
    pub kind: String,
    // None when the file does not say; the parent call's own state is used then.
    pub finished: Option<bool>,
}

impl AgentMeta {
    pub fn from_json(text: &str) -> Self {
        let v: Value = serde_json::from_str(text).unwrap_or_default();
        Self {
            tool_use_id: v["toolUseId"].as_str().map(str::to_string),
            description: v["description"].as_str().map(scrub).unwrap_or_default(),
            kind: v["agentType"].as_str().map(scrub).unwrap_or_default(),
            finished: v["finished"].as_bool(),
        }
    }
}

// What the list and the details view say about a call that started a subagent.
#[derive(Clone, Debug)]
pub struct AgentInfo {
    pub kind: String,
    pub description: String,
    pub running: bool,
    pub usage: Usage,
    pub calls: usize,
}

// One line of the call list as displayed: subagent calls sit under the call that started them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RowInfo {
    // Index into `Calls::list`.
    pub index: usize,
    pub depth: u8,
    pub last: bool,
    pub fold: Option<Fold>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fold {
    pub children: usize,
    pub collapsed: bool,
    // A run of the same tool folded into its first call, rather than the calls of a subagent.
    pub run: bool,
    // For a run: how many different targets (files, patterns, URLs) its calls had.
    pub unique: usize,
}

#[derive(Default)]
pub struct Meta {
    pub title: Option<String>,
    pub branch: Option<String>,
    pub model: Option<String>,
    // Everything the session has used so far, subagents included.
    pub usage: Usage,
    // Claude Code's own running total (subagents included) from its latest `cost-state` line, and how many
    // tokens the main file had counted at that point.
    pub reported: Option<f64>,
    pub reported_at: u64,
    // When the main thread last answered, and how long its prompt cache lives (5 minutes or 1 hour).
    pub last_at: Option<DateTime<Utc>>,
    pub cache_ttl: u64,
    // Estimated usage per model.
    pub models: HashMap<String, Usage>,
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
    // Prompt rows carry what the turn they started used.
    pub usage: Usage,
    // Set for calls that a subagent made: the agent's id, from the `agentId` on every line of its file.
    pub agent: Option<String>,
    // Set on the call that started a subagent, once its result says which agent it was.
    pub agent_result: Option<String>,
    // The kind of agent, from the same result.
    pub agent_type: Option<String>,
    // Prompt rows carry how long the turn they started took.
    turn_ms: Option<i64>,
    start: Option<DateTime<Utc>>,
    end: Option<DateTime<Utc>>,
}

#[derive(Default)]
struct FilterCache {
    key: (String, usize, usize),
    hits: Vec<bool>,
}

// A run of this many finished calls of one tool folds into its first call.
const RUN_MIN: usize = 3;
// Only lookups group: a dozen reads are noise, but each shell command, edit or MCP call says something of its own.
const LOOKUPS: [&str; 6] = ["Read", "Grep", "Glob", "LS", "WebFetch", "WebSearch"];

#[derive(Default)]
pub struct Calls {
    pub list: Vec<Call>,
    pub meta: Meta,
    by_id: HashMap<String, usize>,
    // Transcript lines can repeat; a uuid (plus block slot) marks what was already shown.
    seen: HashSet<String>,
    // A message's usage repeats on each of its content blocks; what was counted per message id.
    counted: HashMap<String, Tokens>,
    pub agents: HashMap<String, AgentMeta>,
    // Narrows the list to the calls that match it; empty shows everything.
    pub filter: String,
    filter_cache: std::cell::RefCell<FilterCache>,
    // What each subagent used, from the usage on its own lines.
    agent_usage: HashMap<String, Usage>,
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
            Some("cost-state") => {
                self.meta.reported = v["totalCostUSD"].as_f64();
                self.meta.reported_at = self.main_tokens();
            }
            Some("assistant" | "user") => {
                let first = self.list.len();
                self.on_message(&v);
                if let Some(agent) = v["agentId"].as_str() {
                    for call in &mut self.list[first..] {
                        call.agent = Some(agent.to_string());
                    }
                }
            }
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
        if !is_user {
            self.count_usage(v);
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

    pub fn register_agent(&mut self, id: &str, meta: AgentMeta) {
        self.agents.insert(id.to_string(), meta);
    }

    // Which call started which subagent. Exact when the call's own result names the agent or the agent's meta file
    // names the call. An agent still running in the background has neither yet, so it is attached by best guess:
    // to the latest Agent, Task or Skill call that began before the agent's first call and has no agent so far.
    fn claims(&self) -> HashMap<usize, String> {
        let mut claims: HashMap<usize, String> = HashMap::new();
        for (i, call) in self
            .list
            .iter()
            .enumerate()
            .filter(|(_, c)| c.agent.is_none())
        {
            let by_meta = || {
                self.agents
                    .iter()
                    .find(|(_, m)| m.tool_use_id.as_deref() == Some(call.id.as_str()))
                    .map(|(id, _)| id.as_str())
            };
            if let Some(agent) = call.agent_result.as_deref().or_else(by_meta) {
                claims.insert(i, agent.to_string());
            }
        }
        let taken: HashSet<&str> = claims.values().map(String::as_str).collect();
        // Each loose agent with the time of its first call, earliest first.
        let mut loose: Vec<(&str, DateTime<Utc>)> = Vec::new();
        for call in &self.list {
            let Some(agent) = call.agent.as_deref().filter(|a| !taken.contains(a)) else {
                continue;
            };
            if let Some(start) = call
                .start
                .filter(|_| !loose.iter().any(|(a, _)| *a == agent))
            {
                loose.push((agent, start));
            }
        }
        loose.sort_by_key(|(_, start)| *start);
        let guesses: Vec<(usize, String)> = loose
            .iter()
            .filter_map(|(agent, start)| {
                let parent = self
                    .list
                    .iter()
                    .enumerate()
                    .filter(|(i, c)| {
                        c.agent.is_none()
                            && !claims.contains_key(i)
                            && matches!(c.name.as_str(), "Agent" | "Task" | "Skill")
                            && c.start.is_some_and(|s| s <= *start)
                    })
                    .map(|(i, _)| i)
                    .next_back()?;
                Some((parent, agent.to_string()))
            })
            .collect();
        // Applied after all are chosen, so two agents never pick the same call within one pass.
        for (parent, agent) in guesses {
            claims.entry(parent).or_insert(agent);
        }
        claims
    }

    // Runs of finished calls of one tool, as (first, last) list indexes. Failed, blocked, interrupted and running
    // calls, subagent calls and the calls that started a subagent break a run, so they always stay visible.
    fn runs(&self, claims: &HashMap<usize, String>) -> Vec<(usize, usize)> {
        let groupable = |i: usize| {
            let c = &self.list[i];
            c.kind == Kind::Tool
                && LOOKUPS.contains(&c.name.as_str())
                && c.agent.is_none()
                && c.status == Status::Ok
                && !c.blocked()
                && !c.interrupted
                && !claims.contains_key(&i)
        };
        let mut runs = Vec::new();
        let mut i = 0;
        while i < self.list.len() {
            if !groupable(i) {
                i += 1;
                continue;
            }
            let mut end = i;
            while end + 1 < self.list.len()
                && groupable(end + 1)
                && self.list[end + 1].name == self.list[i].name
            {
                end += 1;
            }
            if end + 1 - i >= RUN_MIN {
                runs.push((i, end));
            }
            i = end + 1;
        }
        runs
    }

    // The call that started the subagent which made call `i`, or the first call of the run `i` is folded into.
    pub fn parent_of(&self, i: usize) -> Option<usize> {
        let Some(agent) = self.list[i].agent.as_deref() else {
            return self
                .runs(&self.claims())
                .into_iter()
                .find(|&(first, last)| first < i && i <= last)
                .map(|(first, _)| first);
        };
        self.claims()
            .into_iter()
            .find(|(_, a)| a == agent)
            .map(|(parent, _)| parent)
    }

    // Still working? The agent's meta file says when it knows; otherwise its parent call being open is the best sign.
    fn agent_running(&self, parent: &Call, agent: &str) -> bool {
        match self.agents.get(agent).and_then(|m| m.finished) {
            Some(finished) => !finished,
            None => parent.status == Status::Running,
        }
    }

    // For each call that started a subagent: its kind, state, size and what it used.
    pub fn agent_infos(&self) -> HashMap<usize, AgentInfo> {
        let calls_by_agent = self.list.iter().filter_map(|c| c.agent.as_deref()).fold(
            HashMap::<&str, usize>::new(),
            |mut counts, agent| {
                *counts.entry(agent).or_default() += 1;
                counts
            },
        );
        self.claims()
            .into_iter()
            .map(|(i, agent)| {
                let call = &self.list[i];
                let meta = self.agents.get(&agent).cloned().unwrap_or_default();
                let kind = if meta.kind.is_empty() {
                    call.agent_type.clone().unwrap_or_default()
                } else {
                    meta.kind.clone()
                };
                let info = AgentInfo {
                    kind,
                    description: meta.description.clone(),
                    running: self.agent_running(call, &agent),
                    usage: self.agent_usage.get(&agent).copied().unwrap_or_default(),
                    calls: calls_by_agent.get(agent.as_str()).copied().unwrap_or(0),
                };
                (i, info)
            })
            .collect()
    }

    // The list as shown: each subagent's calls right under the call that started it. A finished agent starts folded
    // (a long one would bury the main thread); `toggled` holds the calls whose default the user flipped.
    pub fn rows(&self, toggled: &HashSet<String>) -> Vec<RowInfo> {
        // A filter shows every match on its own, so nothing is grouped while one is active.
        let mut rows = self.all_rows(toggled, self.filter.is_empty());
        if !self.filter.is_empty() {
            let hits = self.filter_hits();
            rows.retain(|r| hits[r.index]);
        }
        rows
    }

    // Every typed word must appear in the call's tool, summary or state ("failed", "blocked", "running").
    fn matches_filter(&self, index: usize) -> bool {
        let call = &self.list[index];
        let state = match call.status {
            Status::Error => "failed error",
            Status::Running => "running",
            Status::Ok => "",
        };
        let extra = if call.blocked() {
            "blocked"
        } else if call.interrupted {
            "interrupted"
        } else {
            ""
        };
        let haystack = format!("{} {} {state} {extra}", call.name, call.summary).to_lowercase();
        // `out:word` looks at what the call printed instead.
        let printed = self
            .filter
            .to_lowercase()
            .contains("out:")
            .then(|| format!("{}\n{}", call.output, call.stderr).to_lowercase());
        self.filter.to_lowercase().split_whitespace().all(|w| {
            match (w.strip_prefix("out:"), &printed) {
                (Some(word), Some(text)) => text.contains(word),
                _ => haystack.contains(w),
            }
        })
    }

    // Which calls match the filter. Searching outputs is slow on a big session, so the answer is kept until the
    // filter, the number of calls or the amount of output changes.
    fn filter_hits(&self) -> Vec<bool> {
        let size: usize = self
            .list
            .iter()
            .map(|c| c.output.len() + c.stderr.len())
            .sum();
        let key = (self.filter.clone(), self.list.len(), size);
        let mut cache = self.filter_cache.borrow_mut();
        if cache.key != key {
            cache.hits = (0..self.list.len())
                .map(|i| self.matches_filter(i))
                .collect();
            cache.key = key;
        }
        cache.hits.clone()
    }

    fn all_rows(&self, toggled: &HashSet<String>, group: bool) -> Vec<RowInfo> {
        let mut by_agent: HashMap<&str, Vec<usize>> = HashMap::new();
        for (i, call) in self.list.iter().enumerate() {
            if let Some(agent) = &call.agent {
                by_agent.entry(agent).or_default().push(i);
            }
        }
        let claims = self.claims();
        let runs = if group {
            self.runs(&claims)
        } else {
            Vec::new()
        };
        let mut claimed: HashSet<&str> = HashSet::new();
        let mut rows = Vec::with_capacity(self.list.len());
        for (i, call) in self.list.iter().enumerate() {
            if call.agent.is_some() {
                continue;
            }
            // A run is shown as its first call; the rest follow it when it is open.
            if runs.iter().any(|&(first, last)| first < i && i <= last) {
                continue;
            }
            if let Some(&(first, last)) = runs.iter().find(|&&(first, _)| first == i) {
                let collapsed = !toggled.contains(&call.id);
                rows.push(RowInfo {
                    index: i,
                    depth: 0,
                    last: false,
                    fold: Some(Fold {
                        children: last - first,
                        collapsed,
                        run: true,
                        unique: self.list[first..=last]
                            .iter()
                            .map(|c| c.summary.as_str())
                            .collect::<HashSet<_>>()
                            .len(),
                    }),
                });
                if !collapsed {
                    for kid in first + 1..=last {
                        rows.push(RowInfo {
                            index: kid,
                            depth: 1,
                            last: kid == last,
                            fold: None,
                        });
                    }
                }
                continue;
            }
            let kids: &[usize] = claims
                .get(&i)
                .and_then(|agent| by_agent.get_key_value(agent.as_str()))
                .map(|(agent, kids)| {
                    claimed.insert(agent);
                    kids.as_slice()
                })
                .unwrap_or(&[]);
            // A finished agent starts folded and a working one open; the user's toggle flips either.
            let working = claims
                .get(&i)
                .is_some_and(|agent| self.agent_running(call, agent));
            let collapsed = !kids.is_empty() && (!working ^ toggled.contains(&call.id));
            rows.push(RowInfo {
                index: i,
                depth: 0,
                last: false,
                fold: (!kids.is_empty()).then_some(Fold {
                    children: kids.len(),
                    collapsed,
                    run: false,
                    unique: 0,
                }),
            });
            if !collapsed {
                for (n, &kid) in kids.iter().enumerate() {
                    rows.push(RowInfo {
                        index: kid,
                        depth: 1,
                        last: n + 1 == kids.len(),
                        fold: None,
                    });
                }
            }
        }
        // Calls from an agent nobody started yet (still running in the background) go at the end, in order.
        let mut orphans: Vec<&Vec<usize>> = by_agent
            .iter()
            .filter(|(a, _)| !claimed.contains(*a))
            .map(|(_, k)| k)
            .collect();
        orphans.sort_by_key(|k| k[0]);
        for kids in orphans {
            for (n, &kid) in kids.iter().enumerate() {
                rows.push(RowInfo {
                    index: kid,
                    depth: 1,
                    last: n + 1 == kids.len(),
                    fold: None,
                });
            }
        }
        rows
    }

    fn on_main_usage(&mut self, v: &Value, usage: Tokens) {
        if usage.write_1h > 0 {
            self.meta.cache_ttl = 3600;
        } else if usage.cache_write > 0 {
            self.meta.cache_ttl = 300;
        }
        if let Some(at) = v["timestamp"]
            .as_str()
            .and_then(|t| DateTime::parse_from_rfc3339(t).ok())
        {
            self.meta.last_at = Some(at.with_timezone(&Utc));
        }
    }

    // The prompts whose turns used the most tokens, heaviest first.
    pub fn heaviest_turns(&self, count: usize) -> Vec<usize> {
        let mut turns: Vec<usize> = (0..self.list.len())
            .filter(|&i| self.list[i].kind == Kind::Prompt && self.list[i].usage.tokens.total() > 0)
            .collect();
        turns.sort_by_key(|&i| std::cmp::Reverse(self.list[i].usage.tokens.total()));
        turns.truncate(count);
        turns
    }

    // Tokens counted from the main transcript alone: subagent files are read after it, so they are left out.
    fn main_tokens(&self) -> u64 {
        let agents: u64 = self.agent_usage.values().map(|u| u.tokens.total()).sum();
        self.meta.usage.tokens.total().saturating_sub(agents)
    }

    // The session's cost, only when Claude Code wrote it into the transcript; true when messages came after that
    // snapshot, so the real figure is higher. Nothing is estimated.
    pub fn cost(&self) -> Option<(f64, bool)> {
        let reported = self.meta.reported?;
        Some((reported, self.main_tokens() > self.meta.reported_at))
    }

    // Adds what an assistant message used, once per message: its usage is repeated on every content block,
    // and the counts can grow while it streams, so only the part beyond what was already counted is added.
    fn count_usage(&mut self, v: &Value) {
        let u = &v["message"]["usage"];
        if !u.is_object() {
            return;
        }
        let n = |key: &str| u[key].as_u64().unwrap_or(0);
        let seen = Tokens {
            input: n("input_tokens"),
            output: n("output_tokens"),
            cache_write: n("cache_creation_input_tokens"),
            cache_read: n("cache_read_input_tokens"),
            write_1h: u["cache_creation"]["ephemeral_1h_input_tokens"]
                .as_u64()
                .unwrap_or(0),
        };
        let id = v["message"]["id"]
            .as_str()
            .or(v["requestId"].as_str())
            .or(v["uuid"].as_str())
            .unwrap_or_default()
            .to_string();
        let before = self.counted.get(&id).copied().unwrap_or_default();
        let merged = before.max(seen);
        if v["agentId"].is_null() {
            self.on_main_usage(v, merged);
        }
        let fresh = merged.since(before);
        self.counted.insert(id, merged);
        if fresh == Tokens::default() {
            return;
        }
        let model = v["message"]["model"].as_str().unwrap_or("");
        self.meta.usage.add(fresh);
        self.meta
            .models
            .entry(model.to_string())
            .or_default()
            .add(fresh);
        if let Some(agent) = v["agentId"].as_str() {
            self.agent_usage
                .entry(agent.to_string())
                .or_default()
                .add(fresh);
        }
        // The turn belongs to the latest prompt.
        if let Some(prompt) = self.list.iter_mut().rev().find(|c| c.kind == Kind::Prompt) {
            prompt.usage.add(fresh);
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
        if let Some(agent) = v["toolUseResult"]["agentId"].as_str() {
            call.agent_result = Some(agent.to_string());
            call.agent_type = v["toolUseResult"]["agentType"].as_str().map(scrub);
        }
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

    #[test]
    fn out_words_search_what_a_call_printed() {
        let mut c = Calls::default();
        for (id, out) in [("a", "all good"), ("b", "ERROR: disk full"), ("c", "done")] {
            c.feed(&format!(
                r#"{{"type":"assistant","uuid":"u{id}","message":{{"content":[{{"type":"tool_use","id":"{id}","name":"Bash","input":{{"command":"run {id}"}}}}]}}}}"#
            ));
            c.feed(&format!(
                r#"{{"type":"user","uuid":"r{id}","message":{{"content":[{{"type":"tool_result","tool_use_id":"{id}","content":"{out}"}}]}}}}"#
            ));
        }
        let toggled = HashSet::new();
        let found = |c: &Calls| c.rows(&toggled).iter().map(|r| r.index).collect::<Vec<_>>();
        c.filter = "out:disk".into();
        assert_eq!(found(&c), [1]);
        c.filter = "out:ERROR bash".into();
        assert_eq!(found(&c), [1]);
        c.filter = "disk".into();
        assert!(
            found(&c).is_empty(),
            "plain words do not look at the output"
        );
        // New output changes the answer without the filter changing.
        c.filter = "out:late".into();
        assert!(found(&c).is_empty());
        c.feed(r#"{"type":"assistant","uuid":"ud","message":{"content":[{"type":"tool_use","id":"d","name":"Bash","input":{"command":"run d"}}]}}"#);
        c.feed(r#"{"type":"user","uuid":"rd","message":{"content":[{"type":"tool_result","tool_use_id":"d","content":"too late"}]}}"#);
        assert_eq!(found(&c), [3]);
    }

    #[test]
    fn three_or_more_finished_calls_of_one_tool_fold_into_the_first() {
        let mut c = Calls::default();
        let mut call = |id: &str, name: &str, error: bool| {
            c.feed(&format!(
                r#"{{"type":"assistant","uuid":"u{id}","message":{{"content":[{{"type":"tool_use","id":"{id}","name":"{name}","input":{{"file_path":"/f{id}"}}}}]}}}}"#
            ));
            c.feed(&format!(
                r#"{{"type":"user","uuid":"r{id}","message":{{"content":[{{"type":"tool_result","tool_use_id":"{id}","content":"x","is_error":{error}}}]}}}}"#
            ));
        };
        // Four reads, a bash, two reads (too few), then three reads with a failure in the middle.
        for (id, name, error) in [
            ("a", "Read", false),
            ("b", "Read", false),
            ("c", "Read", false),
            ("d", "Read", false),
            ("e", "Bash", false),
            ("f", "Read", false),
            ("g", "Read", false),
            ("h", "Read", false),
            ("i", "Read", true),
            ("j", "Read", false),
        ] {
            call(id, name, error);
        }
        let shown = |c: &Calls, toggled: &HashSet<String>| {
            c.rows(toggled)
                .iter()
                .map(|r| (r.index, r.depth))
                .collect::<Vec<_>>()
        };
        let none = HashSet::new();
        // The run of four folds to its first call; the three reads before the failure fold too.
        assert_eq!(shown(&c, &none), [(0, 0), (4, 0), (5, 0), (8, 0), (9, 0)]);
        let rows = c.rows(&none);
        assert_eq!(
            rows[0].fold,
            Some(Fold {
                children: 3,
                collapsed: true,
                run: true,
                unique: 4
            })
        );
        // Open, the other calls of the run sit under it, and each knows its parent.
        let open: HashSet<String> = ["a".to_string()].into();
        assert_eq!(
            &shown(&c, &open)[..5],
            [(0, 0), (1, 1), (2, 1), (3, 1), (4, 0)]
        );
        assert_eq!(c.parent_of(2), Some(0));
        assert_eq!(c.parent_of(0), None);
        // A filter shows every match on its own.
        c.filter = "read".into();
        assert_eq!(c.rows(&none).len(), 9);
    }

    #[test]
    fn a_filter_keeps_only_the_calls_whose_tool_summary_or_state_match() {
        let mut c = Calls::default();
        for (id, name, input) in [
            ("a", "Bash", r#"{"command":"ls"}"#),
            ("b", "mcp__shop__get_order", r#"{"id":"1"}"#),
            ("c", "Bash", r#"{"command":"make"}"#),
        ] {
            c.feed(&format!(
                r#"{{"type":"assistant","uuid":"u{id}","message":{{"content":[{{"type":"tool_use","id":"{id}","name":"{name}","input":{input}}}]}}}}"#
            ));
        }
        c.feed(r#"{"type":"user","uuid":"r","message":{"content":[{"type":"tool_result","tool_use_id":"c","content":"boom","is_error":true}]}}"#);
        let toggled = HashSet::new();
        assert_eq!(c.rows(&toggled).len(), 3);
        c.filter = "mcp".into();
        assert_eq!(
            c.rows(&toggled).iter().map(|r| r.index).collect::<Vec<_>>(),
            [1]
        );
        c.filter = "bash failed".into();
        assert_eq!(
            c.rows(&toggled).iter().map(|r| r.index).collect::<Vec<_>>(),
            [2]
        );
        c.filter = "nothing".into();
        assert!(c.rows(&toggled).is_empty());
    }

    #[test]
    fn only_claude_codes_own_cost_is_reported_and_later_messages_mark_it_as_a_floor() {
        let msg = |id: &str| {
            format!(
                r#"{{"type":"assistant","uuid":"{id}","message":{{"id":"{id}","model":"claude-sonnet-5-5","usage":{{"input_tokens":1000,"output_tokens":0}},"content":[{{"type":"text","text":"{id}"}}]}}}}"#
            )
        };
        let mut c = Calls::default();
        c.feed(&msg("a"));
        assert_eq!(c.cost(), None);
        c.feed(r#"{"type":"cost-state","totalCostUSD":9.0}"#);
        assert_eq!(c.cost(), Some((9.0, false)));
        c.feed(&msg("b"));
        assert_eq!(c.cost(), Some((9.0, true)));
    }

    #[test]
    fn usage_is_counted_once_per_message_and_credited_to_the_turn() {
        let mut c = Calls::default();
        c.feed(r#"{"type":"user","uuid":"p1","origin":{"kind":"human"},"message":{"role":"user","content":"go"}}"#);
        // The same message id on two content blocks, the second with the final output count.
        let block = |uuid: &str, out: u64| {
            format!(
                r#"{{"type":"assistant","uuid":"{uuid}","message":{{"id":"msg_1","model":"claude-sonnet-5-5","usage":{{"input_tokens":1000000,"output_tokens":{out},"cache_read_input_tokens":0}},"content":[{{"type":"text","text":"hi {uuid}"}}]}}}}"#
            )
        };
        c.feed(&block("a1", 10));
        c.feed(&block("a2", 500_000));
        c.feed(&block("a2", 500_000));
        let usage = c.meta.usage;
        assert_eq!(
            (usage.tokens.input, usage.tokens.output),
            (1_000_000, 500_000)
        );
        assert_eq!(c.list[0].usage.tokens.output, 500_000);
    }

    #[test]
    fn subagent_calls_sit_under_the_call_that_started_them() {
        let mut c = Calls::default();
        let use_line = |id: &str, name: &str, agent: Option<&str>| {
            let extra = agent.map_or(String::new(), |a| {
                format!(r#","agentId":"{a}","isSidechain":true"#)
            });
            format!(
                r#"{{"type":"assistant","uuid":"u-{id}"{extra},"message":{{"content":[{{"type":"tool_use","id":"{id}","name":"{name}","input":{{"description":"d {id}","command":"c"}}}}]}}}}"#
            )
        };
        let result = |id: &str, agent: Option<&str>| {
            let extra = agent.map_or(String::new(), |a| {
                format!(r#","toolUseResult":{{"agentId":"{a}"}}"#)
            });
            format!(
                r#"{{"type":"user"{extra},"message":{{"content":[{{"type":"tool_result","tool_use_id":"{id}","content":"ok"}}]}}}}"#
            )
        };
        c.feed(&use_line("t1", "Bash", None));
        c.feed(&use_line("t2", "Agent", None));
        // The subagent's two calls arrive in its own file, before the parent's result.
        c.feed(&use_line("s1", "Read", Some("ag1")));
        c.feed(&use_line("s2", "Grep", Some("ag1")));
        c.register_agent(
            "ag1",
            AgentMeta {
                tool_use_id: Some("t2".into()),
                ..Default::default()
            },
        );
        c.feed(&use_line("t3", "Bash", None));
        let order = |c: &Calls, toggled: &HashSet<String>| -> Vec<(usize, u8)> {
            c.rows(toggled).iter().map(|r| (r.index, r.depth)).collect()
        };
        // Still running: expanded, children right after their parent.
        assert_eq!(
            order(&c, &HashSet::new()),
            [(0, 0), (1, 0), (2, 1), (3, 1), (4, 0)]
        );
        assert_eq!(c.parent_of(2), Some(1));
        // Once the parent's result is in, the finished agent folds by default.
        c.feed(&result("t2", Some("ag1")));
        let rows = c.rows(&HashSet::new());
        assert_eq!(rows.iter().map(|r| r.index).collect::<Vec<_>>(), [0, 1, 4]);
        assert_eq!(
            rows[1].fold,
            Some(Fold {
                children: 2,
                collapsed: true,
                run: false,
                unique: 0
            })
        );
        // Flipping the default expands it again.
        let toggled: HashSet<String> = ["t2".to_string()].into();
        assert_eq!(
            order(&c, &toggled),
            [(0, 0), (1, 0), (2, 1), (3, 1), (4, 0)]
        );
        assert!(c.rows(&toggled)[3].last);
    }

    #[test]
    fn calls_of_an_unclaimed_agent_still_show_up_at_the_end() {
        let mut c = Calls::default();
        c.feed(r#"{"type":"assistant","uuid":"x1","agentId":"ghost","isSidechain":true,"message":{"content":[{"type":"tool_use","id":"g1","name":"Bash","input":{"command":"c"}}]}}"#);
        c.feed(r#"{"type":"assistant","uuid":"m1","message":{"content":[{"type":"tool_use","id":"m","name":"Bash","input":{"command":"c"}}]}}"#);
        let rows = c.rows(&HashSet::new());
        assert_eq!(
            rows.iter().map(|r| (r.index, r.depth)).collect::<Vec<_>>(),
            [(1, 0), (0, 1)]
        );
    }

    fn stamped_use(id: &str, name: &str, agent: Option<&str>, at: &str, out: u64) -> String {
        let extra = agent.map_or(String::new(), |a| {
            format!(r#","agentId":"{a}","isSidechain":true"#)
        });
        format!(
            r#"{{"type":"assistant","uuid":"u-{id}","timestamp":"{at}"{extra},"message":{{"id":"m-{id}","model":"claude-sonnet-5-5","usage":{{"input_tokens":10,"output_tokens":{out}}},"content":[{{"type":"tool_use","id":"{id}","name":"{name}","input":{{"prompt":"p"}}}}]}}}}"#
        )
    }

    fn stamped_result(id: &str, agent: Option<&str>) -> String {
        let extra = agent.map_or(String::new(), |a| {
            format!(r#","toolUseResult":{{"agentId":"{a}","agentType":"web-fetch"}}"#)
        });
        format!(
            r#"{{"type":"user","uuid":"r-{id}"{extra},"message":{{"content":[{{"type":"tool_result","tool_use_id":"{id}","content":"ok"}}]}}}}"#
        )
    }

    #[test]
    fn a_background_agent_attaches_to_the_latest_open_agent_call_before_it_started() {
        let mut c = Calls::default();
        // An agent that finished earlier is claimed exactly through its call's result.
        c.feed(&stamped_use(
            "t1",
            "Agent",
            None,
            "2026-12-12T10:00:00.000Z",
            1,
        ));
        c.feed(&stamped_result("t1", Some("old")));
        c.feed(&stamped_use(
            "s0",
            "Read",
            Some("old"),
            "2026-12-12T10:00:02.000Z",
            1,
        ));
        // A background agent: its call returned at once with no agent id, and the agent's own calls follow.
        c.feed(&stamped_use(
            "t2",
            "Agent",
            None,
            "2026-12-12T10:01:00.000Z",
            1,
        ));
        c.feed(&stamped_result("t2", None));
        c.feed(&stamped_use(
            "s1",
            "Grep",
            Some("new"),
            "2026-12-12T10:01:05.000Z",
            40,
        ));
        // Its meta file says it is still working, so it is open under its parent.
        c.register_agent(
            "new",
            AgentMeta {
                finished: Some(false),
                ..Default::default()
            },
        );
        assert_eq!(c.parent_of(1), Some(0));
        assert_eq!(c.parent_of(3), Some(2));
        // The nesting follows: the new agent's call sits under t2, not at the end of the list.
        let rows: Vec<(usize, u8)> = c
            .rows(&HashSet::new())
            .iter()
            .map(|r| (r.index, r.depth))
            .collect();
        assert!(rows.windows(2).any(|w| w == [(2, 0), (3, 1)]), "{rows:?}");
    }

    #[test]
    fn an_agent_with_no_call_before_it_is_not_guessed_onto_anything() {
        let mut c = Calls::default();
        c.feed(&stamped_use(
            "s1",
            "Grep",
            Some("early"),
            "2026-12-12T10:00:00.000Z",
            1,
        ));
        c.feed(&stamped_use(
            "t1",
            "Agent",
            None,
            "2026-12-12T10:05:00.000Z",
            1,
        ));
        assert_eq!(c.parent_of(0), None);
    }

    #[test]
    fn an_agent_knows_whether_it_is_running_what_it_is_and_what_it_used() {
        let mut c = Calls::default();
        c.feed(&stamped_use(
            "t1",
            "Agent",
            None,
            "2026-12-12T10:00:00.000Z",
            1,
        ));
        c.feed(&stamped_result("t1", Some("ag")));
        c.feed(&stamped_use(
            "s1",
            "Read",
            Some("ag"),
            "2026-12-12T10:00:02.000Z",
            40,
        ));
        c.feed(&stamped_use(
            "s2",
            "Grep",
            Some("ag"),
            "2026-12-12T10:00:03.000Z",
            60,
        ));
        // The call's result came back, but the agent's own meta says it is still going.
        c.register_agent(
            "ag",
            AgentMeta {
                finished: Some(false),
                ..Default::default()
            },
        );
        let info = c.agent_infos().remove(&0).unwrap();
        assert!(info.running);
        assert_eq!(info.calls, 2);
        assert_eq!(info.usage.tokens.output, 100);
        // The kind falls back to the one in the call's result while the meta file has none.
        assert_eq!(info.kind, "web-fetch");
        c.register_agent(
            "ag",
            AgentMeta {
                finished: Some(true),
                kind: "general-purpose".into(),
                ..Default::default()
            },
        );
        let info = c.agent_infos().remove(&0).unwrap();
        assert!(!info.running);
        assert_eq!(info.kind, "general-purpose");
        // With no word from the meta file, a finished parent call means a finished agent.
        c.register_agent("ag", AgentMeta::default());
        assert!(!c.agent_infos()[&0].running);
        // A running agent opens by default and a finished one folds.
        c.register_agent(
            "ag",
            AgentMeta {
                finished: Some(false),
                ..Default::default()
            },
        );
        assert_eq!(
            c.rows(&HashSet::new())[0].fold.map(|f| f.collapsed),
            Some(false)
        );
        c.register_agent(
            "ag",
            AgentMeta {
                finished: Some(true),
                ..Default::default()
            },
        );
        assert_eq!(
            c.rows(&HashSet::new())[0].fold.map(|f| f.collapsed),
            Some(true)
        );
    }
}
