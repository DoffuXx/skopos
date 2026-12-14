use regex::Regex;
use std::sync::OnceLock;

// Strip control chars (ANSI escapes would corrupt the TUI), then redact likely secrets.
pub fn scrub(s: &str) -> String {
    clean(s, " ")
}

// Same as scrub, but a tab becomes four spaces so code keeps its indentation (diffs, written files).
pub fn scrub_code(s: &str) -> String {
    clean(s, "    ")
}

// Colored tool output (npm, CI logs) carries escape sequences; without this only the ESC byte is dropped
// and "[31m" is left behind as visible text.
fn strip_ansi(s: &str) -> std::borrow::Cow<'_, str> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(r"\x1b\[[0-9;:?]*[ -/]*[@-~]|\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)").unwrap()
    });
    re.replace_all(s, "")
}

fn clean(s: &str, tab: &str) -> String {
    let s = &*strip_ansi(s);
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(
            r#"(?i)(sk-[a-z0-9_-]{20,}|gh[pousr]_[a-z0-9]{30,}|AKIA[0-9A-Z]{16}|bearer\s+[a-z0-9._~+/=-]{20,}|(?:api[_-]?key|token|secret|passw(?:or)?d)["']?\s*[=:]\s*["']?[^\s"',;]+)"#,
        )
        .unwrap()
    });
    let mut text = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\t' => text.push_str(tab),
            '\n' => text.push('\n'),
            c if !c.is_control() => text.push(c),
            _ => {}
        }
    }
    re.replace_all(&text, "[REDACTED]").into_owned()
}

#[cfg(test)]
mod tests {
    use super::{scrub, scrub_code};

    #[test]
    fn redacts_secrets_and_strips_escapes() {
        assert_eq!(scrub("API_TOKEN=abc123 ok"), "API_[REDACTED] ok");
        // The whole sequence goes, not just the ESC byte, so no "[31m" is left on screen.
        assert_eq!(scrub("\x1b[31mred\x1b[0m"), "red");
        assert_eq!(
            scrub("\x1b[1;32mok\x1b[39;49m \x1b]8;;http://x\x07link\x1b]8;;\x07"),
            "ok link"
        );
        assert!(scrub("key sk-abcdefghijklmnopqrstuvwxyz").contains("[REDACTED]"));
    }

    #[test]
    fn code_keeps_indentation_from_tabs() {
        assert_eq!(scrub("a\tb"), "a b");
        assert_eq!(scrub_code("\treturn 1;"), "    return 1;");
    }
}
