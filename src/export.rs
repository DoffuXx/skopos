use crate::parse::{Call, Kind, Status};

// A long output would bury the rest of the log; a reader who needs all of it has the call open next to it.
const MAX_OUTPUT_LINES: usize = 40;

// The turn the call at `index` belongs to (its prompt and everything Claude did for it) as a Markdown log,
// ready to paste into an issue or a chat.
pub fn turn(list: &[Call], index: usize) -> String {
    let start = list[..=index.min(list.len().saturating_sub(1))]
        .iter()
        .rposition(|c| c.kind == Kind::Prompt)
        .unwrap_or(0);
    let end = list[start + 1..]
        .iter()
        .position(|c| c.kind == Kind::Prompt)
        .map_or(list.len(), |p| start + 1 + p);
    let mut out = String::new();
    for call in &list[start..end] {
        match call.kind {
            Kind::Prompt => out.push_str(&format!("## You\n\n{}\n\n", call.output.trim())),
            Kind::Narration => out.push_str(&format!("{}\n\n", call.output.trim())),
            Kind::Tool => tool(call, &mut out),
        }
    }
    out.trim_end().to_string() + "\n"
}

fn tool(call: &Call, out: &mut String) {
    let failed = if call.status == Status::Error {
        " (failed)"
    } else {
        ""
    };
    out.push_str(&format!("### {}{failed}\n\n", call.display_name()));
    if !call.input.trim().is_empty() {
        out.push_str(&format!(
            "```{}\n{}\n```\n\n",
            call.input_lang,
            call.input.trim()
        ));
    }
    let text = [call.output.trim(), call.stderr.trim()]
        .into_iter()
        .filter(|t| !t.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    if text.is_empty() {
        return;
    }
    let lines: Vec<&str> = text.lines().collect();
    out.push_str("```\n");
    for line in lines.iter().take(MAX_OUTPUT_LINES) {
        out.push_str(line);
        out.push('\n');
    }
    if lines.len() > MAX_OUTPUT_LINES {
        out.push_str(&format!(
            "… {} more lines\n",
            lines.len() - MAX_OUTPUT_LINES
        ));
    }
    out.push_str("```\n\n");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::Calls;

    #[test]
    fn a_turn_exports_its_prompt_calls_and_outputs_but_not_the_next_turn() {
        let mut c = Calls::default();
        for line in [
            r#"{"type":"user","uuid":"p1","origin":{"kind":"human"},"message":{"role":"user","content":"run the tests"}}"#,
            r#"{"type":"assistant","uuid":"a1","message":{"content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"npm test"}}]}}"#,
            r#"{"type":"user","uuid":"r1","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"1 failed","is_error":true}]}}"#,
            r#"{"type":"user","uuid":"p2","origin":{"kind":"human"},"message":{"role":"user","content":"second question"}}"#,
        ] {
            c.feed(line);
        }
        let log = turn(&c.list, 1);
        assert!(log.starts_with("## You\n\nrun the tests"), "{log}");
        assert!(log.contains("### Bash (failed)"), "{log}");
        assert!(
            log.contains("npm test") && log.contains("1 failed"),
            "{log}"
        );
        assert!(!log.contains("second question"), "{log}");
    }
}
