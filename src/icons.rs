// Status icons are bare glyphs; tool, branch and model icons carry their trailing space (or are empty in plain mode).
pub struct Icons {
    pub ok: &'static str,
    pub error: &'static str,
    pub running: &'static str,
    pub blocked: &'static str,
    pub interrupted: &'static str,
    pub background: &'static str,
    pub prompt: &'static str,
    pub narration: &'static str,
    pub branch: &'static str,
    pub model: &'static str,
    pub image: &'static str,
    pub warn: &'static str,
    // Header strip: cost and prompt cache; each carries its trailing space.
    pub cost: &'static str,
    pub cache: &'static str,
    // Flow view: the rounded ends of a chip, the start node of a pipeline, and the heading icon.
    pub cap_left: &'static str,
    pub cap_right: &'static str,
    pub flow_node: &'static str,
    pub flow_link: &'static str,
    nerd: bool,
}

impl Icons {
    // Codepoints are Font Awesome (nf-fa-*) and Devicons (nf-dev-*), stable across Nerd Fonts v2 and v3.
    pub fn nerd() -> Self {
        Self {
            ok: "\u{f00c}",
            error: "\u{f00d}",
            running: "\u{f110}",
            blocked: "\u{f05e}",
            interrupted: "\u{f04d}",
            background: "\u{f021}",
            prompt: "\u{f007}",
            narration: "\u{f0e5}",
            branch: "\u{e725} ",
            model: "\u{f2db} ",
            image: "\u{f03e}",
            warn: "\u{f071}",
            cost: "\u{f155} ",
            cache: "\u{f017} ",
            // Powerline half-circles, so a chip is a pill and matches the rounded frames.
            cap_left: "\u{e0b6}",
            cap_right: "\u{e0b4}",
            flow_node: "\u{f111}",
            flow_link: "\u{f0c1} ",
            nerd: true,
        }
    }

    // Plain Unicode for terminals without a Nerd Font.
    pub fn plain() -> Self {
        Self {
            ok: "✓",
            error: "✗",
            running: "…",
            blocked: "⊘",
            interrupted: "■",
            background: "⟳",
            prompt: "▶",
            narration: "·",
            branch: "",
            model: "",
            image: "▣",
            warn: "⚠",
            cost: "",
            cache: "cache ",
            cap_left: "",
            cap_right: "",
            flow_node: "●",
            flow_link: "",
            nerd: false,
        }
    }

    // A glyph for what a pipeline stage does (filter, sort, download...), keyed by its command name.
    pub fn stage(&self, command: &str) -> &'static str {
        if !self.nerd {
            return "";
        }
        // Skip env assignments and wrappers: `LANG=C sudo sort` is a sort.
        let word = command
            .split_whitespace()
            .find(|w| !w.contains('=') && !matches!(*w, "sudo" | "time" | "env" | "nice"))
            .unwrap_or("");
        match word.rsplit('/').next().unwrap_or(word) {
            "cat" | "less" | "more" | "tac" | "bat" => "\u{f15b} ",
            "grep" | "egrep" | "fgrep" | "rg" | "ag" => "\u{f0b0} ",
            "sort" | "uniq" | "comm" => "\u{f160} ",
            "head" | "tail" => "\u{f0ca} ",
            "sed" | "awk" | "cut" | "tr" | "jq" | "xargs" | "paste" => "\u{f0ad} ",
            "curl" | "wget" => "\u{f019} ",
            "wc" => "\u{f292} ",
            "tee" => "\u{f0c7} ",
            "ls" | "find" | "fd" | "du" | "tree" => "\u{f07b} ",
            "cd" => "\u{f07c} ",
            "git" => "\u{f126} ",
            "docker" | "docker-compose" | "podman" => "\u{e7b0} ",
            "npm" | "npx" | "node" | "yarn" | "pnpm" | "bun" => "\u{e718} ",
            "python" | "python3" | "pip" | "pip3" | "uv" => "\u{e73c} ",
            "cargo" | "rustc" => "\u{e7a8} ",
            "ps" | "top" | "htop" | "kill" => "\u{f085} ",
            "make" | "cmake" => "\u{f1b2} ",
            "echo" | "printf" => "\u{f075} ",
            _ => "\u{f120} ",
        }
    }

    // The glyph for a call: what it does for a shell command, the kind of file for file tools, the server for MCP.
    pub fn call(&self, call: &crate::parse::Call) -> &'static str {
        if !self.nerd {
            return "";
        }
        match call.name.as_str() {
            "Bash" => self.stage(call.input.lines().next().unwrap_or("")),
            "Read" | "Edit" | "MultiEdit" | "Write" | "NotebookEdit" => {
                file_glyph(call.file_path.as_deref().unwrap_or(""), &call.name)
            }
            name if name.starts_with("mcp__") => server_glyph(call.server().unwrap_or("")),
            name => self.tool(name),
        }
    }

    pub fn tool(&self, name: &str) -> &'static str {
        if !self.nerd {
            return "";
        }
        match name {
            "Bash" => "\u{f120} ",
            "Read" => "\u{f15b} ",
            "Edit" | "MultiEdit" | "NotebookEdit" => "\u{f040} ",
            "Write" => "\u{f0c7} ",
            "Grep" | "Glob" => "\u{f422} ",
            "WebFetch" | "WebSearch" => "\u{f0ac} ",
            "Task" | "Agent" => "\u{f085} ",
            "Skill" => "\u{f0d0} ",
            "TodoWrite" => "\u{f046} ",
            n if n.starts_with("mcp__") => "\u{f1e6} ",
            _ => "\u{f0ad} ",
        }
    }
}

// Only kinds a glyph shows without doubt: code, config, text, image, document, archive. Anything else keeps the
// tool's own glyph, since a wrong glyph is worse than a generic one.
fn file_glyph(path: &str, tool: &str) -> &'static str {
    let ext = path.rsplit_once('.').map_or("", |(_, e)| e).to_lowercase();
    match ext.as_str() {
        "rs" | "ts" | "tsx" | "js" | "jsx" | "mjs" | "php" | "py" | "go" | "rb" | "java" | "c"
        | "cpp" | "h" | "cs" | "swift" | "kt" | "sh" | "sql" | "css" | "scss" | "html" | "vue"
        | "svelte" => "\u{f1c9} ",
        "json" | "yaml" | "yml" | "toml" | "ini" | "env" | "lock" | "xml" => "\u{f013} ",
        "md" | "mdx" | "txt" | "rst" => "\u{f0f6} ",
        "png" | "jpg" | "jpeg" | "gif" | "svg" | "webp" | "ico" => "\u{f1c5} ",
        "pdf" => "\u{f1c1} ",
        "zip" | "tar" | "gz" | "tgz" => "\u{f1c6} ",
        _ => match tool {
            "Read" => "\u{f15b} ",
            "Write" => "\u{f0c7} ",
            _ => "\u{f040} ",
        },
    }
}

// MCP servers by what they are, matched on the server's name; unknown servers keep the plug.
fn server_glyph(server: &str) -> &'static str {
    let s = server.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| s.contains(w));
    if has(&["github"]) {
        "\u{f09b} "
    } else if has(&["slack"]) {
        "\u{f198} "
    } else if has(&["gmail", "mail"]) {
        "\u{f0e0} "
    } else if has(&["calendar"]) {
        "\u{f073} "
    } else if has(&["drive", "google"]) {
        "\u{f1a0} "
    } else if has(&["chrome", "browser", "devtools", "playwright", "puppeteer"]) {
        "\u{f268} "
    } else if has(&[
        "database", "postgres", "mysql", "mongo", "sqlite", "sql", "db",
    ]) {
        "\u{f1c0} "
    } else if has(&["figma", "design", "mermaid"]) {
        "\u{f1fc} "
    } else if has(&[
        "jira",
        "atlassian",
        "linear",
        "clickup",
        "asana",
        "monday",
        "trello",
    ]) {
        "\u{f0ae} "
    } else if has(&["notion", "obsidian", "docs", "confluence"]) {
        "\u{f15c} "
    } else if has(&["context7", "search", "scholar"]) {
        "\u{f422} "
    } else if has(&["sentry", "datadog", "flare", "ray", "evidence"]) {
        "\u{f188} "
    } else {
        "\u{f1e6} "
    }
}

#[cfg(test)]
mod tests {
    use super::Icons;

    #[test]
    fn nerd_has_tool_glyphs_and_plain_has_none() {
        let (nerd, plain) = (Icons::nerd(), Icons::plain());
        assert_ne!(nerd.tool("Bash"), nerd.tool("Read"));
        assert_eq!(nerd.tool("SomethingNew"), "\u{f0ad} ");
        assert_eq!(plain.tool("Bash"), "");
    }

    #[test]
    fn calls_get_a_glyph_by_server_file_kind_and_command() {
        let nerd = Icons::nerd();
        // Built through the parser, the way real calls are.
        let call = |name: &str, path: &str, command: &str| {
            let input = serde_json::json!({"file_path": path, "command": command});
            let mut calls = crate::parse::Calls::default();
            calls.feed(
                &serde_json::json!({"type":"assistant","message":{"content":[{"type":"tool_use","id":"t","name":name,"input":input}]}})
                    .to_string(),
            );
            calls.list.remove(0)
        };
        assert_ne!(
            nerd.call(&call("mcp__github__list", "", "")),
            nerd.call(&call("mcp__slack__send", "", ""))
        );
        assert_eq!(nerd.call(&call("mcp__unknown__x", "", "")), "\u{f1e6} ");
        assert_ne!(
            nerd.call(&call("Edit", "src/a.rs", "")),
            nerd.call(&call("Edit", "docs/a.png", ""))
        );
        assert_eq!(nerd.call(&call("Read", "weird.xyz", "")), "\u{f15b} ");
        assert_eq!(
            nerd.call(&call("Bash", "", "grep x f")),
            nerd.stage("grep x")
        );
        assert_eq!(Icons::plain().call(&call("Bash", "", "ls")), "");
    }

    #[test]
    fn stages_get_a_glyph_by_command_name_ignoring_wrappers_and_paths() {
        let nerd = Icons::nerd();
        assert_eq!(nerd.stage("grep -v x"), nerd.stage("/usr/bin/rg x"));
        assert_eq!(nerd.stage("LANG=C sudo sort -u"), nerd.stage("sort"));
        assert_ne!(nerd.stage("grep x"), nerd.stage("sort"));
        assert_eq!(nerd.stage("some-new-tool"), "\u{f120} ");
        assert_eq!(Icons::plain().stage("grep x"), "");
    }

    #[test]
    fn plain_uses_no_private_use_glyphs() {
        let plain = Icons::plain();
        let all = [
            plain.ok,
            plain.error,
            plain.running,
            plain.blocked,
            plain.interrupted,
            plain.background,
            plain.prompt,
            plain.narration,
            plain.warn,
            plain.cap_left,
            plain.cap_right,
            plain.cost,
            plain.cache,
            plain.flow_node,
            plain.flow_link,
        ];
        assert!(
            all.iter()
                .all(|s| s.chars().all(|c| !('\u{e000}'..='\u{f8ff}').contains(&c)))
        );
    }
}
