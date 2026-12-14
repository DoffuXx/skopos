# Records docs/demo.gif from the synthetic examples/demo-session.jsonl.
# Run from the repo root after `cargo build --release`:  vhs examples/demo.tape
# Needs a font with Nerd Font glyphs (for example JetBrainsMono Nerd Font, or any font plus Symbols Nerd Font).
Output docs/demo.gif

Set FontFamily "JetBrains Mono"
Set FontSize 15
Set Width 1280
Set Height 680
Set Padding 14
Set Theme "Catppuccin Mocha"
Set WindowBar Colorful
Set TypingSpeed 0

# Launch off-camera so the shell prompt never appears.
# HOME points at examples/home, so the chat picker lists made-up sessions instead of real ones.
Hide
Type "P=examples/home/.claude/projects; touch -h -d '5 minutes ago' $P/-work-shop-api/4c1e*.jsonl; touch -d '3 hours ago' $P/-work-reports-web/*; touch -d '2 days ago' $P/-work-shop-api/a93b*; touch -d '4 days ago' $P/-work-docs-site/*; touch -d '6 days ago' $P/-work-realtime-gateway/*; touch -d '1 hour ago' $P/-work-docs-site/5be0*.jsonl; touch -h -d '2 hours ago' $P/-work-shop-ops/*.jsonl; rm -rf /tmp/skopos-demo-config"
Enter
# The fake claude script gives a canned answer, so the recording needs no network or login.
Type "XDG_CONFIG_HOME=/tmp/skopos-demo-config HOME=$PWD/examples/home SKOPOS_CLAUDE=examples/fake-claude.sh ./target/release/skopos $PWD/$P/-work-shop-api/4c1e0a52-7f3d-4b9a-a6c8-1e2f3d4b5c6d.jsonl"
Enter
Sleep 1s
Show

Sleep 1.2s
Type "g"
Sleep 1s

# prompt, narration, then the failing test run (stderr split out)
Down
Down
Sleep 1.8s

# Enter opens the full details view: metadata, stderr, raw input
Enter
Sleep 3s
Escape
Sleep 0.6s

# Read: syntax-highlighted TypeScript
Down
Down
Sleep 2.5s

# Edit: a numbered diff of the change
Down
Down
Sleep 3s

# Bash with a secret redacted in the command
Down
Sleep 1.8s

# git diff, highlighted
Down
Sleep 2.2s

# a JSON result from a database tool, drawn as a table
Down
Down
Sleep 3s

# force-push blocked by the permission classifier; ask Claude about it (canned answer here)
Down
Down
Sleep 1.2s
Enter
Sleep 1.5s
Type "a"
Sleep 400ms
Type@50ms "why was this blocked?"
Sleep 600ms
Enter
Sleep 3.5s
Escape
Sleep 500ms

# a Markdown table in the agent's narration
Down
Sleep 3.5s

# nested JSON as a tree: guides, short objects folded, long strings wrapped, line breaks marked
Down
Sleep 400ms
Enter
Sleep 3.5s
Escape
Sleep 500ms

# i opens the session stats; : opens the command palette
Type "i"
Sleep 3s
Escape
Sleep 500ms
Type ":"
Sleep 600ms
Type@80ms "theme"
Sleep 1.5s
Escape
Sleep 500ms

# / filters the list as you type: only the Bash calls stay; esc clears it
Type "/"
Type@80ms "bash"
Sleep 1.8s
Enter
Escape
Sleep 600ms

# --- output UX: jump to the error, search, layout, themes, chats ---

# the failing test run again: e jumps to the next error line, / searches the output
Type "g"
Down
Down
Sleep 800ms
Enter
Sleep 1s
Type "e"
Sleep 1.8s
Type "/"
Type@60ms "expected"
Enter
Sleep 2.5s
Escape
Escape
Sleep 500ms

# resize, stack and swap the panes
Type "]"
Type "]"
Sleep 1.2s
Type "o"
Sleep 2s
Type "o"
Type "s"
Sleep 2s
Type "s"
Type "["
Type "["
Sleep 800ms

# t cycles the built-in themes
Type "t"
Sleep 1.4s
Type "t"
Sleep 1.4s
Type "t"
Sleep 1.4s
Type "t"
Sleep 1.4s

# ! lists every failed, blocked or interrupted call; ? shows every key
Type "g"
Sleep 600ms
Type "!"
Sleep 2.5s
Escape
Sleep 500ms
Type "?"
Sleep 3s
Escape
Sleep 500ms

# p opens the chat picker; typing filters, enter opens. This chat has a subagent.
Type "p"
Sleep 1.4s
Type@80ms "subag"
Sleep 1.4s
Enter
Sleep 1.5s

# the subagent's calls fold under the call that started it: l unfolds, h folds
Type "g"
Down
Down
Down
Sleep 1.5s
Type "l"
Sleep 3s
Type "h"
Sleep 1.5s

# another chat: pipelines drawn as a rail, a docker ps table, a CI log with a strip of steps
Type "p"
Sleep 1.2s
Type@80ms "ops"
Sleep 1.2s
Enter
Sleep 1.5s
Type "g"
Down
Sleep 3s
Down
Down
Down
Down
Sleep 3s

# here-documents: a file written from a heredoc, and a commit message lifted out of its quotes
Down
Sleep 3s
Down
Down
Sleep 3.5s

# tab steps to the next older chat, shift+tab back
Tab
Sleep 1.8s
Shift+Tab
Sleep 2s
