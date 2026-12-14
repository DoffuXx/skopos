# Skopos

A terminal viewer for what Claude Code is doing, live. Commands on the left, their output on the right, and Enter for the full details.

![Skopos following a Claude Code session](docs/demo.gif)

Skopos tails the session transcript in `~/.claude/projects` and pairs each tool call with its result. It is read-only and nothing leaves your machine.

## Install

Download the archive for your platform from the [Releases page](https://github.com/DoffuXx/skopos/releases), check it against its `.sha256` file and unpack it. From 0.3.0 on, each release has Linux, macOS and Windows builds (0.2.0 has Linux only). Or build from source:

```sh
cargo install --git https://github.com/DoffuXx/skopos
```

## Run

```sh
cargo run --release                          # follow the newest session
cargo run --release -- path/to/session.jsonl # follow a specific transcript
cargo run --release -- examples/demo-session.jsonl  # try the synthetic demo
```

Use a release build: the syntax highlighter is slow in debug.

| Flag | Effect |
| --- | --- |
| `--theme NAME\|FILE` | a [built-in theme](#themes) or a TOML file (also `SKOPOS_THEME`) |
| `--no-mouse` | leave the mouse to the terminal, so you can select text (also `SKOPOS_MOUSE=off`) |
| `--plain` | standard Unicode icons instead of Nerd Font glyphs (also `SKOPOS_ICONS=plain`) |
| `-h`, `--help` | usage |

## Keys

Press `?` in the app for this list.

**Command list**

| Key | Action |
| --- | --- |
| `j` / `k` (or ↑ / ↓) | select a row; folded subagent calls are skipped |
| `Enter` | open the details view for the selected row |
| `J` / `K` (or PageDown / PageUp) | scroll the output pane |
| `f` | toggle follow |
| `g` / `G` | top / bottom (`G` resumes follow) |
| `h` / `l` | fold / unfold the calls a subagent made |
| `e` / `E` | next / previous failed, blocked or interrupted call |
| `!` | list every failed, blocked or interrupted call |
| `[` / `]` | make the command list narrower / wider |
| `s` | swap the two panes |
| `o` | stack the panes (list on top) or put them side by side |
| `q` | quit |

**Details view**

| Key | Action |
| --- | --- |
| `j` / `k` | scroll a line |
| `J` / `K` | scroll a page |
| `g` / `G` | top / bottom |
| `/` | search the output (case-insensitive); `Enter` jumps to the first match |
| `n` / `N` | next / previous match |
| `e` / `E` | next / previous error line |
| `a` | ask Claude about the call |
| `Esc` | clear the search, then go back (`q` or `Enter` go back at once) |

**Anywhere**

| Key | Action |
| --- | --- |
| `y` | copy the selected call's output to the clipboard |
| `/` | filter the list by tool, summary or state (`failed`, `blocked`); `out:word` searches what calls printed |
| `Y` | copy the whole turn as a Markdown log |
| `p` | open the chat picker (a chat opens in a new tab) |
| `L` / `H` / `w` | next / previous tab, close the tab |
| `:` | command palette: find any action by name |
| `i` | session stats: tokens per model, heaviest turns |
| `u` | jump to the turn that used the most tokens |
| `Tab` / `Shift+Tab` | next older / next newer chat |
| `t` | cycle the built-in themes |
| `v` | switch the flow view (pipelines, CI steps) on or off |
| `m` | mouse on or off |
| `?` | the key list |

## What it shows

- Your prompts (with how long each turn took), the agent's narration between commands, and every tool call.
- Markdown in narration and prompts: tables drawn as boxes (wrapped to fit the pane), `**bold**`, `` `code` ``, headings and highlighted code fences.
- Per call: status, duration (live for running calls), `↳` for subagent calls, and whether the permission classifier accepted or blocked it.
- stdout and stderr kept apart, with the harness's "Shell cwd was reset" noise removed.
- **Edits as diffs.** `Edit` and `Write` show what changed: line numbers on both sides, +/- markers, syntax colors, and a `+2 -1` badge in the list.
- **Output drawn by its shape.** JSON is pretty-printed, and an array of objects (a database result) becomes a table with columns in query order. Markdown results from MCP tools get headings, tables and highlighted fences. Image results show their type and size.
- **Logs you can skim.** Error and warning lines are colored, `passed` goes green, and `path:line:col` and URLs stand out. Paths like `src/errors/x.ts` and counts like `0 errors` are not flagged.
- **Pipelines you can read.** A command with `|`, `&&`, `||` or `;` is drawn as a flow, one stage per line (see [the flow view](#the-flow-view)). Short one-liners stay as they are, and the raw input below still shows the command as sent.
- **Column output as tables.** `ps aux`, `docker ps`, `kubectl get` and anything else that is a header over aligned columns is drawn as a table, with numbers right-aligned and empty cells (a container with no ports) kept in place.
- **CI logs, cleaned up.** GitHub Actions output (`gh run view --log`) loses its timestamps and gets a strip of steps on top with each one's result and duration. `##[group]` blocks are indented, and `##[error]` / `##[warning]` lines are marked `✗` and `⚠`, so `e` jumps straight to the failure. Color escape codes are stripped from all output.
- **Long lines wrap** with a dim `↪` on each continuation row, so a wrapped line never reads as a new one.
- **Long logs keep both ends.** Past 2,000 lines you get the first 400, a `… N lines hidden …` marker, and the rest from the end, because a build's verdict is at the bottom. A `Read` keeps the start of the file.
- Syntax highlighting for Bash commands, SQL queries, `Read` output (by file extension, with right-aligned line numbers) and diffs.
- Background commands (`run_in_background`) stream live, because Claude Code writes their output to a file as they run.
- The details view adds metadata (times, tool ID, permission, output size) and the raw tool input.
- Secrets that look like API keys, tokens or passwords are redacted before display.

## Find your way around

- **Search.** In the details view, `/` takes a query, highlights every match and jumps to the first. `n` and `N` step through them, and the footer shows `3/12`.
- **Jump to errors.** `e` and `E` move between error lines, using the same rules that color them red, so `src/errors/x.ts` and `0 errors` are skipped.
- **Copy.** `y` puts the selected call's output and stderr on the clipboard, with secrets redacted like on screen. It uses the terminal's clipboard escape (OSC 52), so it works over SSH and in WSL if your terminal supports it; inside tmux, set `set -g set-clipboard on`.
- **Layout.** `[` and `]` resize the panes, `s` swaps them, `o` stacks them. On a wide terminal the details view stops stretching at 140 columns.
- **Problems.** `!` lists every failed, blocked or interrupted call with the line that says why; `Enter` goes to it. `e` and `E` step through them from the list, and the title shows how many there are (`⚠ 3`).
- **Mouse.** Click a row to select it and double-click to open its details. The wheel moves the selection over the list and scrolls the output pane when the pointer is over it. In the picker and the problems list, click a row to choose it, or click outside to close. `m` turns the mouse off, so the terminal can select text again (or start with `--no-mouse`).
- **Chats.** `p` opens a picker over your 200 newest sessions, with the project, age and title of each. Type to filter (every word must match), `↑`/`↓` to move, `Enter` to open. `Tab` and `Shift+Tab` step to the next older or newer chat without opening the picker.

## Subagents

Claude Code writes each subagent's calls to its own file, `<session>/subagents/agent-<id>.jsonl`. Skopos follows those files and nests the calls under the one that started the subagent:

```
✓ 16.9s  Agent  ▾ 2 calls  Read the Laravel blog
  ├─✓ 1.3s  ↳WebFetch  https://…
  ╰─✓ 0.2s  ↳SubagentHandback
```

Three or more lookups in a row (`Read`, `Grep`, `Glob`, `LS`, `WebFetch`, `WebSearch`) fold into the first call as `Read ▸ ×12 · 6 files` (the target count shows only when some repeat), so a long exploration does not push the real work off screen. `l` opens the run and `h` folds it; a failed or running call is never hidden inside one, and shell commands, edits and MCP calls are never grouped.

A subagent that is still running is open, so you can watch it work. Once it finishes it folds to `▸ 2 calls`, because a long one (hundreds of calls) would bury the main thread. `l` unfolds it and `h` folds it again; on one of its calls, `h` folds the parent and moves up to it. A call that started a subagent says what it used (`▸ 3 calls · 72.3k tok`) and `⟳ running` while the agent is still working. Its details open with the agent's kind and state, its description, how many calls it made and what it used, then the prompt it was given and what it handed back, both as readable text:

```
 agent · general-purpose ▶ ✓ finished ▶
Scan docs for stale examples
3 calls · 72.3k tokens

── prompt ──
Check docs/checkout.md against src/checkout.ts and list examples that no longer match.

── result ──
Found 2 stale examples in docs/checkout.md: …
```

A background agent has no result yet, so it is attached to the latest Agent, Task or Skill call that began before the agent's first call, as a best guess that the exact link replaces once the result arrives. An agent that started before any such call is listed at the end instead.

## JSON

JSON results and tool inputs draw as a tree rather than a wall of braces: a guide per nesting level, short objects folded onto one line, long strings wrapped under their key, and a string's own line breaks shown as real lines marked `↵`:

```
{
│ "id": "ord_1042",
│ "customer": {"name": "Dana Lee", "tags": ["vip", "beta"]},
│ "note": "Customer asked for a gift receipt.↵
│  Please ship before the holidays and include the code
│  from the newsletter."
}
```

An array of objects (database rows, API lists) is still a table.

## Tokens and cost

The footer shows what the chat has used so far, subagents included: `↑528.4k ↓289.1k ⚡42.7M`. `↑` is new input plus cache writes, `↓` is output and `⚡` is cache reads. Each prompt row and its details show what that turn used, `u` jumps to the heaviest turn, and `i` opens the session stats.

The top-right frame shows the session's cost only when Claude Code wrote it into the transcript itself (`$15.43`, or `$15.43+` when newer messages came after its last snapshot). Skopos does not price tokens on its own, because a guess would not be a number you could trust.

## Remembered settings

Skopos remembers your theme (if it is a built-in), the pane layout, the flow view and the mouse setting in `~/.config/skopos/state.toml`. A `--theme` flag or your own `theme.toml` always wins over the remembered theme.

## The flow view

Pipelines and CI logs are drawn as a flow instead of a wall of text.

A shell pipeline becomes a rail. Each stage hangs off it with a glyph for what it does (filter, sort, download, git...), the connector says how the stage is reached, and the last node is the result:

![A command chain drawn as a rail, with connectors and notes](docs/flow-rail.png)

- `▶` data flows into the next stage (`|`), `✓` runs if the last one succeeded (`&&`), `✗` runs if it failed (`||`).
- Notes point out what the command does to the data that its name does not: `2>&1` (stderr merged into stdout), `> file` (writes), `>> file` (appends), `2>/dev/null` (stderr discarded), `tee file` (also saves to) and `< file` (reads).
- The final node shows the result: done, failed or running, and how many lines of output (and stderr) came back.

A GitHub Actions log gets a strip of steps, colored by result, with how long each took:

![A CI log with a strip of steps, green for passed, red for failed](docs/flow-ci.png)

Here-documents are lifted out of the command and drawn as a block under the stage they feed, highlighted in the language they are written in (taken from the file they are written to, the command reading them, or their tag):

- `cat > config.json <<'EOF' … EOF` shows `cat > config.json` with the JSON underneath.
- `python3 - <<EOF … EOF` shows the Python, and any command after it follows as the next stage.
- `git commit -m "$(cat <<'EOF' … EOF)"` shows `git commit -m "…"` with the message as its own block, instead of a wall of quoted text.
- A multi-line script is one stage per line, with comments kept. A body longer than 40 lines shows how many more there are.

Press `v` to switch the flow view off and see the plain command and cleaned log instead. The look needs a [Nerd Font](https://www.nerdfonts.com) for the arrows and glyphs; with `--plain` the arrows become `▶` and the glyphs are dropped, and everything still lines up.

## Ask Claude

In the details view, press `a`, type a question (or just press Enter for "explain this step and flag anything risky"), and the answer appears under the details, with tables rendered like everywhere else.

This runs your own `claude` CLI in print mode with no tools and no saved session, so it needs `claude` on your `PATH` and does not add a transcript. **It sends the call's command and output to Claude**, with secrets redacted the same way as on screen, and only when you press Enter on the question; the prompt line says so. Set `SKOPOS_CLAUDE` to use a different program.

## Themes

Nine built-in themes: `default`, `gruvbox`, `nord`, `dracula`, `tokyo-night`, `catppuccin`, `solarized-dark`, `solarized-light` and `one-dark`. Pick one with `--theme NAME`, or press `t` to cycle through them live. `default` follows your terminal's background; the others paint the whole screen. For example `gruvbox`:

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

`examples/demo-session.jsonl` is a synthetic session (a made-up project with a placeholder token), and `examples/home` holds a few made-up chats for the picker, so the GIF and screenshot contain no real data (the tape sets `HOME` to that folder). The answer in the Ask step of the GIF is canned: `examples/fake-claude.sh` stands in for `claude`. `examples/pipelines.jsonl` is a second synthetic session with a pipeline, `ps`, `docker ps` and a CI log: `cargo run --release -- examples/pipelines.jsonl`. To re-record the GIFs with [VHS](https://github.com/charmbracelet/vhs), after `cargo build --release`:

```sh
vhs examples/demo.tape
vhs examples/gruvbox.tape && rm docs/gruvbox.gif
```

## Limits

- Error and warning coloring is a keyword heuristic, so an unusual log format may be missed or over-colored.
- Cost is an estimate (see above). A running background agent is attached to its parent by best guess, so with several started at once it can land under the wrong call until their results arrive.
- Mouse support takes over the terminal's own text selection; use `m` to switch it off, or hold Shift while dragging in most terminals.
- The rail shows what the command says, not what each stage printed: the transcript only keeps the final output.
- A command with unbalanced quotes or brackets, or one that ends on a dangling operator, is shown as written. A here-document with no closing line is taken to run to the end of the command, as a shell would.
- A table is drawn only when every line fits the header's columns, so a ragged or wrapped listing stays plain text. CI cleanup recognizes GitHub Actions logs only.
- Search covers the details view only, and a match split across a wrapped line break is not found.
- Images are described, not displayed.
- A foreground command's output reaches the transcript only after it exits, so Skopos cannot show it mid-run. Background commands do stream.
- It reads Claude Code's internal transcript format, which can change between versions.
- The bundled syntax grammars have no TypeScript or Vue; those map to JavaScript and HTML.

Built with [Ratatui](https://ratatui.rs) from the official [simple template](https://github.com/ratatui/templates/tree/main/simple).

## License

MIT, see [LICENSE](LICENSE).
