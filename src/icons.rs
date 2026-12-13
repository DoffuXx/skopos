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
            nerd: false,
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
        ];
        assert!(
            all.iter()
                .all(|s| s.chars().all(|c| !('\u{e000}'..='\u{f8ff}').contains(&c)))
        );
    }
}
