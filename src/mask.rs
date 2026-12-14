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

struct Patterns {
    // Everything here is replaced whole with [REDACTED].
    secret: Regex,
    // scheme://user:password@host keeps the scheme, user and host, so only the password goes.
    url_password: Regex,
}

fn patterns() -> &'static Patterns {
    static P: OnceLock<Patterns> = OnceLock::new();
    P.get_or_init(|| {
        let parts = [
            // Provider tokens with a recognizable prefix.
            r"sk-[a-z0-9_-]{20,}",
            r"gh[pousr]_[a-z0-9]{30,}",
            r"github_pat_[a-z0-9_]{40,}",
            r"glpat-[a-z0-9_-]{20,}",
            r"xox[baprs]-[a-z0-9-]{10,}",
            r"npm_[a-z0-9]{36}",
            r"AIza[0-9a-z_-]{35}",
            r"[sr]k_(?:live|test)_[a-z0-9]{16,}",
            r"A(?:KIA|SIA)[0-9A-Z]{16}",
            // A JWT is three base64url parts; the first two start with the encoded `{"`.
            r"eyJ[a-z0-9_-]{8,}\.eyJ[a-z0-9_-]{8,}\.[a-z0-9_-]{8,}",
            // A private key spans lines; if the output was cut before the END line, everything after BEGIN goes.
            r"-----BEGIN [A-Z ]*PRIVATE KEY-----(?:[\s\S]*?-----END [A-Z ]*PRIVATE KEY-----|[\s\S]*)",
            r"(?:bearer|basic)\s+[a-z0-9._~+/=-]{20,}",
            // key=value style: the whole assignment, so the value cannot leak next to a redacted name.
            r#"(?:api[_-]?key|access[_-]?key|private[_-]?key|credentials?|token|secret|passw(?:or)?d)["']?\s*[=:]\s*["']?[^\s"',;]+"#,
        ];
        Patterns {
            secret: Regex::new(&format!("(?i)(?:{})", parts.join("|"))).unwrap(),
            url_password: Regex::new(r"(?i)(?P<head>[a-z][a-z0-9+.-]*://[^\s:/@]+:)[^\s@/]+@").unwrap(),
        }
    })
}

fn clean(s: &str, tab: &str) -> String {
    let s = &*strip_ansi(s);
    let mut text = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\t' => text.push_str(tab),
            '\n' => text.push('\n'),
            c if !c.is_control() => text.push(c),
            _ => {}
        }
    }
    let p = patterns();
    let text = p.url_password.replace_all(&text, "${head}[REDACTED]@");
    p.secret.replace_all(&text, "[REDACTED]").into_owned()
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
    fn redacts_tokens_keys_and_passwords_in_common_shapes() {
        // Fake values, built to look like the real shapes.
        let jwt = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.abcdefghijklmnop";
        let pem =
            "-----BEGIN RSA PRIVATE KEY-----\nMIIBOgIBAAJBAK\nline2\n-----END RSA PRIVATE KEY-----";
        let cases = [
            (
                format!("Authorization: Bearer {jwt}"),
                "Authorization: [REDACTED]",
            ),
            (format!("jwt is {jwt} ok"), "jwt is [REDACTED] ok"),
            (format!("key:\n{pem}\nafter"), "key:\n[REDACTED]\nafter"),
            (
                "postgres://admin:hunter2@db.internal:5432/app".to_string(),
                "postgres://admin:[REDACTED]@db.internal:5432/app",
            ),
            (
                "slack xoxb-1234567890-abcdefghij".to_string(),
                "slack [REDACTED]",
            ),
            (
                "npm_abcdefghijklmnopqrstuvwxyz0123456789".to_string(),
                "[REDACTED]",
            ),
            (
                "STRIPE sk_live_abcdefghijklmnop1234".to_string(),
                "STRIPE [REDACTED]",
            ),
            (
                "PRIVATE_KEY=abc123 CLIENT_SECRET=zzz".to_string(),
                "[REDACTED] CLIENT_[REDACTED]",
            ),
            (
                "Authorization: Basic dXNlcjpwYXNzd29yZDEyMzQ1Njc4".to_string(),
                "Authorization: [REDACTED]",
            ),
        ];
        for (input, expected) in cases {
            assert_eq!(scrub(&input), expected, "{input}");
        }
    }

    #[test]
    fn a_truncated_private_key_is_redacted_to_the_end() {
        assert_eq!(
            scrub("x\n-----BEGIN PRIVATE KEY-----\nMIIEvQIBADAN\nmore"),
            "x\n[REDACTED]"
        );
    }

    #[test]
    fn ordinary_text_with_similar_words_is_left_alone() {
        for text in [
            "tokens: 5 used",
            "the author wrote https://example.com/a/b",
            "git@github.com:org/repo.git",
            "https://user@example.com/path",
            "a.b.c is not a jwt",
            "-----BEGIN CERTIFICATE-----\nMIIC\n-----END CERTIFICATE-----",
        ] {
            assert_eq!(scrub(text), text);
        }
    }

    #[test]
    fn code_keeps_indentation_from_tabs() {
        assert_eq!(scrub("a\tb"), "a b");
        assert_eq!(scrub_code("\treturn 1;"), "    return 1;");
    }
}
