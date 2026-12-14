# Changelog

All notable changes to Skopos are listed here. The format follows [Keep a Changelog](https://keepachangelog.com), and the project uses [semantic versioning](https://semver.org) (pre-1.0, so a minor version may change behavior).

## [Unreleased]

### Fixed
- **Polish.** A row that does not fit now ends in `…` instead of being cut mid-word, an empty list or output pane says what it is waiting for (and the chat picker says when there are no chats), the toast ("copied 12 lines") is a pill on the right so the key hints stay visible, the selected narration row is no longer dimmed, and "copied 1 line" is singular.
- **Popups sat on the wrong background.** They cleared their area to the terminal's own color while the rest of the screen used the theme's, which left an off-color rectangle with square corners showing past the rounded border. Popups now fill with the theme's background, and the screen behind them is dimmed so the popup is the one thing in focus.
- **The key list was clipped on the right,** and the session stats repeated their title as a heading and colored model names like keys. The problems popup was 24 rows tall for a single problem; popups are now sized to what they hold.
- **Big transcripts no longer freeze the start.** A 240 MB session (15,000 lines) showed nothing for over 100 seconds because every line was cut out of the buffer separately, which moved the rest of the file each time, and the whole file was read before the first frame. Lines are now split in one pass and the file is read in 8 MB pieces: the first frame appears in about a quarter of a second, the footer shows `⟳ loading 42%`, the keys work while it loads, and the whole file is in after about 3 seconds.

### Changed
- **Dollars are shown only when they are exact.** The session cost is Claude Code's own total from the transcript (`cost-state`, written in most sessions), shown as `$15.43`, or `$15.43+` when newer messages came after its last snapshot. Skopos no longer prices tokens itself: the old per-turn, per-agent and per-session `~$` estimates were off by 5-15% and, on resumed sessions, by 2-3x, so they are gone along with the price table. Tokens, which are counted exactly, are shown instead.

### Added
- **Search what a call printed.** In the list filter, a word written `out:word` matches the call's output and stderr instead of its tool and summary (`out:timeout bash` finds the shell calls that printed "timeout"). The answer is kept between frames, so it stays fast on a 240 MB session.
- **`paused · 3 new`.** While follow is off the footer counts the calls that arrived, and `G` jumps to them.
- **Tabs remember their place.** Coming back to a tab selects the call you left it on, once it has been read back in.
- **Runs fold.** Three or more finished lookups in a row (`Read`, `Grep`, `Glob`, `LS`, `WebFetch`, `WebSearch`) fold into the first, shown as `Read ▸ ×12 · 6 files` (the count of different targets appears only when some repeat); `l` opens it into a tree and `h` folds it again, from any call inside it. A failed, blocked, interrupted or running call breaks a run so it always stays visible, shell commands, edits, MCP calls and subagents are never grouped, and a filter shows every match on its own.
- **Glyphs that say something.** MCP calls get a glyph by server (GitHub, Slack, mail, calendar, Drive, browser, database, design, tracker, docs, search, monitoring; unknown servers keep the plug), file tools by kind of file (code, config, text, image, PDF, archive), and shell commands by what they run (`git`, `docker`, `grep`...). A call that failed tints its glyph.
- **List filter (`/`).** Type words to narrow the list as you type; each must match a call's tool, summary or state (`failed`, `blocked`, `running`). `enter` keeps the filter, `esc` clears it; the title shows it.
- **Turn export (`Y`).** Copies the whole turn the selected call belongs to (prompt, calls, inputs, outputs) as a Markdown log, with long outputs cut to 40 lines.
- **Less repetition.** The output pane no longer repeats the app name, the footer no longer repeats the failed-call count or the file name, the details view drops its `Tool` and `Finished` rows (the title and `Started` + `Duration` say the same), and a cold prompt cache is dim instead of red.
- **Design tokens.** One `style` module now defines the spacing, rounded frames, text roles (heading, key, muted, selected, JSON syntax) and popup shape; the panes, tab strip, header, footer hints, chat picker, problems list, palette, help and stats all draw from it, so they look alike and a theme change reaches everything. Text no longer touches the frame: every pane and popup has a column of padding, and a thin rule separates a call's header from its body.
- **One theme everywhere.** Search hits and step chips took their colors from the terminal or from fixed values, so they could clash with the theme. They now come from the active theme, with the text on a filled color derived from that color.
- **Readable JSON.** JSON results and tool inputs draw as a tree: a guide (`│`) per nesting level, short objects and arrays folded onto one line, long strings wrapped under their key, a string's own line breaks shown as lines (`↵`), commas kept, and very large arrays cut with a count. Arrays of objects are still shown as tables.
- **Session info on the frame.** There is no header row: the top-right pane's border carries the running call (a spinner and its elapsed time), Claude Code's own session cost, the model, and the prompt cache only while it is about to expire (when the transcript has shown its lifetime). On a narrow pane it moves to the other one. The pane in use has an accent border and the other is quiet. This saves a screen row and drops the app-name badge.
- **Tabs.** A chat chosen in the picker opens in a new tab; the strip appears once two are open. `L` and `H` step through them, `w` closes one, a click switches. A tab reloads its chat when you return to it, so the selection is not kept. `Tab` and `Shift+Tab` still step through all chats in the current tab.
- **Tokens per turn.** Each prompt row shows how many tokens its turn used; `u` jumps to the heaviest one.
- **Session stats (`i`).** The cost, tokens by kind, tokens per model and the five heaviest turns.
- **Command palette (`:`).** Type a few words to find any action by name and run it.
- **Subagent details.** A call that started a subagent shows its cost and `⟳ running` on its row, and its details open with the agent's kind, state, description, call count and token cost, followed by the prompt it was given and the result it handed back as readable Markdown.
- **Running agents attach sooner.** A background agent is placed under its parent as soon as it starts, by best guess, instead of at the end of the list until its result arrives. A running agent stays open and a finished one folds.

### Changed
- Per-agent token and cost figures come from the usage on the agent's own lines, and the agent's meta file is re-read until it says it has finished.

## [0.3.0] - 2026-12-14

### Added
- **Flow view.** A shell pipeline or `&&` chain is drawn as a rail: a glyph per stage, a connector for how the stage is reached (`▶` data flows, `✓` on success, `✗` on failure), notes for what it does to the data (`2>&1`, `>`, `>>`, `/dev/null`, `tee`, `<`) and a result node with the call's status and output size. A GitHub Actions log gets a strip of colored step chips with durations. Nerd Font glyphs, with plain fallbacks. `v` switches it off.
- **Here-documents and multi-line scripts.** `<<'EOF' … EOF` bodies are drawn as highlighted blocks under their stage, and the `$(cat <<'EOF' … )` commit-message pattern is lifted out of its quotes. A multi-line script is one stage per line, comments kept.
- **Column output as tables.** `ps aux`, `docker ps`, `kubectl get` and similar listings are drawn as tables, with empty cells kept in place.
- **CI log cleanup.** GitHub Actions logs lose their timestamps, steps get headers, `##[group]` blocks are indented and `##[error]` / `##[warning]` lines are marked.
- **Problems view** (`!`): every failed, blocked or interrupted call with the line that says why. `e` / `E` step through them, and the list title shows `⚠ N`.
- **Subagent nesting.** Calls from subagents (written by Claude Code to `<session>/subagents/agent-<id>.jsonl`) are shown under the call that started them. Finished agents fold to `▸ N calls`; `h` / `l` fold and unfold.
- **Tokens and cost.** The footer shows `↑in ↓out ⚡cache · ~$cost`, and a prompt's details show what its turn used. Usage is counted once per message. The dollar figure is an estimate.
- **Mouse support.** Click to select, double-click to open, wheel to move or scroll, clickable popups. `m` toggles it and `--no-mouse` starts without it.
- **`?` key help**, scrollbars on the panes.
- **Remembered settings.** Theme (built-in), pane layout, flow view and mouse are kept in `~/.config/skopos/state.toml`.
- **Release workflow.** Pushing a `v*` tag builds Linux, macOS and Windows archives with checksums and attaches them to the release.
- An Install section in the README, and a re-recorded demo.

### Changed
- The footer shows short hints on the left and stats on the right, and drops whole hints when short of room instead of cutting one in half.
- Color escape sequences are stripped whole from all output, so `[31m` no longer shows up as text.
- `t` starts from the theme in use instead of repeating it.

### Security
- Secret redaction now also covers JWTs, PEM private keys (even truncated), passwords in URLs, Slack, GitLab, npm, Stripe, Google and fine-grained GitHub tokens, and basic auth.

## [0.2.0] - 2026-12-14

### Added
- Search in the details view (`/`, `n` / `N`) and jumping between error lines (`e` / `E`).
- Copy the selected output to the clipboard (`y`, through the terminal's OSC 52 escape).
- Resizable, swappable and stackable panes (`[` `]`, `s`, `o`).
- A chat picker (`p`) with live filtering, and `Tab` / `Shift+Tab` to step between chats.
- Seven more themes: nord, dracula, tokyo-night, catppuccin, solarized-dark, solarized-light and one-dark. `t` cycles them.

### Changed
- Long lines wrap with a `↪` marker on each continuation row.
- Long logs keep both the start and the end instead of only the start, so the error at the bottom of a build log is no longer cut off.

### Changed
- **Dollars are shown only when they are exact.** The session cost is Claude Code's own total from the transcript (`cost-state`, written in most sessions), shown as `$15.43`, or `$15.43+` when newer messages came after its last snapshot. Skopos no longer prices tokens itself: the old per-turn, per-agent and per-session `~$` estimates were off by 5-15% and, on resumed sessions, by 2-3x, so they are gone along with the price table. Tokens, which are counted exactly, are shown instead.

### Added
- First release: a terminal viewer that follows a Claude Code session live, with commands on the left and their output on the right, a details view, syntax highlighting for commands, file reads and diffs, output drawn by its shape (JSON tables, Markdown, colored logs), themes, Nerd Font icons and an "Ask Claude" key. Secrets that look like API keys are redacted before display.

[0.3.0]: https://github.com/DoffuXx/skopos/compare/v0.2.0...v0.3.0
[0.2.0]: https://github.com/DoffuXx/skopos/releases/tag/v0.2.0
