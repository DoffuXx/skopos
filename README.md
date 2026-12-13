# Skopos

A terminal viewer for what Claude Code is doing, live. Commands on the left, their output on the right, and Enter for the full details.

![Skopos following a Claude Code session](docs/demo.gif)

Skopos tails the session transcript in `~/.claude/projects` and pairs each tool call with its result. It is read-only and nothing leaves your machine.

## Run

```sh
cargo run --release                          # follow the newest session
cargo run --release -- path/to/session.jsonl # follow a specific transcript
cargo run --release -- examples/demo-session.jsonl  # try the synthetic demo
```

Use a release build: the syntax highlighter is slow in debug.

| Flag | Effect |
| --- | --- |
| `--theme NAME\|FILE` | `default`, `gruvbox`, or a TOML file (also `SKOPOS_THEME`) |
| `--plain` | standard Unicode icons instead of Nerd Font glyphs (also `SKOPOS_ICONS=plain`) |
| `-h`, `--help` | usage |

## Keys

| Key | Action |
| --- | --- |
| `j` / `k` | select a row |
| `Enter` | open the details view for the selected row |
| `J` / `K` (or PageDown / PageUp) | scroll the output pane |
| `f` | toggle follow |
| `g` / `G` | top / bottom (`G` resumes follow) |
| `q` | quit |

In the details view: `j`/`k` scroll a line, `J`/`K` a page, `g`/`G` top and bottom, `a` asks Claude about the call, `Esc`, `q` or `Enter` go back.

## What it shows

- Your prompts (with how long each turn took), the agent's narration between commands, and every tool call.
- Markdown in narration and prompts: tables drawn as boxes (wrapped to fit the pane), `**bold**`, `` `code` ``, headings and highlighted code fences.
- Per call: status, duration (live for running calls), `↳` for subagent calls, and whether the permission classifier accepted or blocked it.
- stdout and stderr kept apart, with the harness's "Shell cwd was reset" noise removed.
- **Edits as diffs.** `Edit` and `Write` show what changed: line numbers on both sides, +/- markers, syntax colors, and a `+2 -1` badge in the list.
- **Output drawn by its shape.** JSON is pretty-printed, and an array of objects (a database result) becomes a table with columns in query order. Markdown results from MCP tools get headings, tables and highlighted fences. Image results show their type and size.
- **Logs you can skim.** Error and warning lines are colored, `passed` goes green, and `path:line:col` and URLs stand out. Paths like `src/errors/x.ts` and counts like `0 errors` are not flagged.
- Syntax highlighting for Bash commands, SQL queries, `Read` output (by file extension) and diffs.
- Background commands (`run_in_background`) stream live, because Claude Code writes their output to a file as they run.
- The details view adds metadata (times, tool ID, permission, output size) and the raw tool input.
- Secrets that look like API keys, tokens or passwords are redacted before display.

## Ask Claude

In the details view, press `a`, type a question (or just press Enter for "explain this step and flag anything risky"), and the answer appears under the details, with tables rendered like everywhere else.

This runs your own `claude` CLI in print mode with no tools and no saved session, so it needs `claude` on your `PATH` and does not add a transcript. **It sends the call's command and output to Claude**, with secrets redacted the same way as on screen, and only when you press Enter on the question; the prompt line says so. Set `SKOPOS_CLAUDE` to use a different program.

## Themes

`default` follows your terminal's background. `gruvbox` paints the whole screen:

![Skopos with the gruvbox theme](docs/gruvbox.png)

A custom theme is a small TOML file. Every key is optional and `base` picks the palette you start from:

```toml
base = "gruvbox"
bg = "#1d2021"   # "none" keeps your terminal's background
red = "#fb4934"
```

Use it with `--theme my-theme.toml`, or save it as `~/.config/skopos/theme.toml` to make it the default. See [examples/theme.toml](examples/theme.toml) for every key. One palette drives both the interface and the code highlighting.

## Icons

Skopos uses [Nerd Font](https://www.nerdfonts.com) glyphs by default, so run it in a terminal using a Nerd Font. Without one, pass `--plain`.

## Demo

`examples/demo-session.jsonl` is a synthetic session (a made-up project with a placeholder token), so the GIF and screenshot contain no real data. The answer in the Ask step of the GIF is canned: `examples/fake-claude.sh` stands in for `claude`. To re-record them with [VHS](https://github.com/charmbracelet/vhs), after `cargo build --release`:

```sh
vhs examples/demo.tape
vhs examples/gruvbox.tape && rm docs/gruvbox.gif
```

## Limits

- Error and warning coloring is a keyword heuristic, so an unusual log format may be missed or over-colored.
- Images are described, not displayed.
- A foreground command's output reaches the transcript only after it exits, so Skopos cannot show it mid-run. Background commands do stream.
- It reads Claude Code's internal transcript format, which can change between versions.
- The bundled syntax grammars have no TypeScript or Vue; those map to JavaScript and HTML.

Built with [Ratatui](https://ratatui.rs) from the official [simple template](https://github.com/ratatui/templates/tree/main/simple).

## License

MIT, see [LICENSE](LICENSE).
