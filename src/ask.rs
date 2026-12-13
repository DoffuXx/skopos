use crate::{
    mask::scrub,
    parse::{Call, Kind, Status},
};
use std::{
    io::Write,
    process::{Command, Stdio},
    sync::mpsc::Sender,
    thread,
};

pub const DEFAULT_QUESTION: &str =
    "Explain what happened in this step and flag anything that looks wrong or risky.";
// A huge result would be slow and costly to send, and the start of it is what matters.
const MAX_CHARS: usize = 20_000;
const SYSTEM: &str = "You explain one step of an AI coding agent's session to the developer watching it in a terminal viewer. Be concise and concrete. Reply in short Markdown paragraphs; use a table only to compare several items.";

pub enum Ask {
    Pending { question: String },
    Done { question: String, answer: String },
    Failed { question: String, error: String },
}

pub type Reply = (usize, Result<String, String>);

// Everything here comes from the already-scrubbed call, so secrets masked on screen are masked in the prompt too.
pub fn prompt(call: &Call, question: &str) -> String {
    let mut out = String::new();
    if call.kind == Kind::Tool {
        let status = match call.status {
            Status::Running => "still running",
            Status::Ok => "ok",
            Status::Error => "error",
        };
        out.push_str(&format!("Tool: {}\nStatus: {status}\n", call.name));
        out.push_str(&format!("\nInput:\n{}\n", clip(&call.input)));
        if !call.output.is_empty() {
            out.push_str(&format!("\nOutput:\n{}\n", clip(&call.output)));
        }
        if !call.stderr.is_empty() {
            out.push_str(&format!("\nStderr:\n{}\n", clip(&call.stderr)));
        }
        if let Some(d) = call.decision.as_ref().filter(|d| !d.accepted) {
            out.push_str(&format!(
                "\nThe permission system blocked this call ({}).\n",
                d.by
            ));
        }
    } else {
        out.push_str(&format!(
            "Message from {}:\n{}\n",
            call.name,
            clip(&call.output)
        ));
    }
    out.push_str(&format!("\nQuestion: {question}\n"));
    out
}

fn clip(text: &str) -> String {
    if text.chars().count() <= MAX_CHARS {
        return text.to_string();
    }
    let head: String = text.chars().take(MAX_CHARS).collect();
    format!("{head}\n… (truncated)")
}

// Runs the user's own `claude` CLI: print mode, no tools (it only reads the text), no saved session
// (so the question does not show up as a new transcript).
pub fn spawn(index: usize, prompt: String, tx: Sender<Reply>) {
    thread::spawn(move || {
        let program = std::env::var("SKOPOS_CLAUDE").unwrap_or_else(|_| "claude".into());
        let args = [
            "-p",
            "--no-session-persistence",
            "--tools",
            "",
            "--append-system-prompt",
            SYSTEM,
        ];
        // The receiver is gone only when Skopos is quitting, so a failed send needs no handling.
        let _ = tx.send((index, run(&program, &args, &prompt)));
    });
}

fn run(program: &str, args: &[&str], input: &str) -> Result<String, String> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => format!("`{program}` was not found on PATH"),
            _ => e.to_string(),
        })?;
    if let Some(mut stdin) = child.stdin.take() {
        // A child that exits early closes the pipe; its own error below is the useful one.
        let _ = stdin.write_all(input.as_bytes());
    }
    let output = child.wait_with_output().map_err(|e| e.to_string())?;
    let stdout = scrub(String::from_utf8_lossy(&output.stdout).trim());
    if output.status.success() && !stdout.is_empty() {
        return Ok(stdout);
    }
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    Err(match (stderr.is_empty(), stdout.is_empty()) {
        (false, _) => stderr,
        (true, false) => stdout,
        (true, true) => format!("{program} exited with {}", output.status),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::Calls;

    fn call() -> Call {
        let mut calls = Calls::default();
        calls.feed(r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"ls /nope"}}]}}"#);
        calls.feed(r#"{"type":"user","toolUseResult":{"stderr":"No such file"},"message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"ls: cannot access","is_error":true}]}}"#);
        calls.list.remove(0)
    }

    #[test]
    fn prompt_carries_the_call_and_the_question() {
        let text = prompt(&call(), "why did it fail?");
        for needle in [
            "Tool: Bash",
            "Status: error",
            "ls /nope",
            "ls: cannot access",
            "No such file",
            "Question: why did it fail?",
        ] {
            assert!(text.contains(needle), "missing {needle:?} in:\n{text}");
        }
    }

    #[test]
    fn huge_output_is_clipped() {
        let mut call = call();
        call.output = "x".repeat(MAX_CHARS * 2);
        let text = prompt(&call, "q");
        assert!(text.contains("… (truncated)"));
        assert!(text.len() < MAX_CHARS + 2_000);
    }

    #[test]
    fn missing_program_gives_a_clear_error() {
        let err = run("skopos-no-such-program", &[], "hi").unwrap_err();
        assert!(err.contains("was not found on PATH"), "{err}");
    }

    #[cfg(unix)]
    #[test]
    fn pipes_the_prompt_in_and_the_answer_out() {
        assert_eq!(run("cat", &[], "hello").unwrap(), "hello");
        assert!(run("false", &[], "").unwrap_err().contains("exited with"));
    }
}
