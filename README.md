# Skopos

A terminal viewer for what Claude Code is doing, live. Commands on the left, their output on the right.

Skopos tails the session transcript in `~/.claude/projects` and pairs each tool call with its result.

## Run

```sh
cargo run --release              # follow the newest session
cargo run --release -- file.jsonl  # follow a specific transcript
```

## Keys

| Key | Action |
| --- | --- |
| `j` / `k` | select call |
| `J` / `K` (or PageDown / PageUp) | scroll output |
| `f` | toggle follow |
| `g` / `G` | top / bottom (and resume follow) |
| `q` | quit |

## What it shows

- Per call: status, duration (live for running calls), `↳` for subagent calls.
- Background commands (`run_in_background`) stream live, because Claude Code writes their output to a file as they run.
- Syntax highlighting: Bash commands, `Read` output (by file extension), diffs, and JSON tool input. Use a release build; the highlighter is slow in debug.
- Secrets that look like API keys, tokens or passwords are redacted before display.

## Limits

- A foreground command's output reaches the transcript only after it exits, so Skopos cannot show it mid-run.
- It reads Claude Code's internal transcript format, which can change between versions.
- Read-only; nothing leaves your machine.

Built with [Ratatui](https://ratatui.rs) from the official [simple template](https://github.com/ratatui/templates/tree/main/simple).

## License

MIT, see [LICENSE](LICENSE).
