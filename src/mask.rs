use regex::Regex;
use std::sync::OnceLock;

// Strip control chars (ANSI escapes would corrupt the TUI), then redact likely secrets.
pub fn scrub(s: &str) -> String {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(
            r#"(?i)(sk-[a-z0-9_-]{20,}|gh[pousr]_[a-z0-9]{30,}|AKIA[0-9A-Z]{16}|bearer\s+[a-z0-9._~+/=-]{20,}|(?:api[_-]?key|token|secret|passw(?:or)?d)["']?\s*[=:]\s*["']?[^\s"',;]+)"#,
        )
        .unwrap()
    });
    let clean: String = s
        .chars()
        .map(|c| if c == '\t' { ' ' } else { c })
        .filter(|c| *c == '\n' || !c.is_control())
        .collect();
    re.replace_all(&clean, "[REDACTED]").into_owned()
}

#[cfg(test)]
mod tests {
    use super::scrub;

    #[test]
    fn redacts_secrets_and_strips_escapes() {
        assert_eq!(scrub("API_TOKEN=abc123 ok"), "API_[REDACTED] ok");
        assert_eq!(scrub("\x1b[31mred\x1b[0m"), "[31mred[0m");
        assert!(scrub("key sk-abcdefghijklmnopqrstuvwxyz").contains("[REDACTED]"));
    }
}
