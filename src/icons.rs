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
    // Header strip: cost, context window and prompt cache; each carries its trailing space.
    pub cost: &'static str,
    pub context: &'static str,
    pub cache: &'static str,
    // Flow view: the arrow that joins two chips, the start node of a pipeline, and the heading icon.
    pub chip_cap: &'static str,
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
            context: "\u{f1c0} ",
            cache: "\u{f017} ",
            // Powerline glyphs: the solid right arrow is drawn in one chip's color over the next chip's.
            chip_cap: "\u{e0b0}",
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
            context: "ctx ",
            cache: "cache ",
            chip_cap: "▶",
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

    pub fn tool(&self, name: &str) -> &'static str {
        if !self.nerd {
            return "";
        }
        match name {
            "Bash" => "\u{f120} ",
            "Read" => "\u{f15b} ",
            "Edit" | "MultiEdit" | "NotebookEdit" => "\u{f040} ",
            "Write" => "\u{f0c7} ",
            "Grep" | "Glob" => "\u{f002} ",
            "WebFetch" | "WebSearch" => "\u{f0ac} ",
            "Task" | "Agent" => "\u{f085} ",
            "Skill" => "\u{f0d0} ",
            "TodoWrite" => "\u{f046} ",
            n if n.starts_with("mcp__") => "\u{f1e6} ",
            _ => "\u{f0ad} ",
        }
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
            plain.chip_cap,
            plain.flow_node,
            plain.flow_link,
        ];
        assert!(
            all.iter()
                .all(|s| s.chars().all(|c| !('\u{e000}'..='\u{f8ff}').contains(&c)))
        );
    }
}
