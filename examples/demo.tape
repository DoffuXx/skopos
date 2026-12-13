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
Hide
Type "./target/release/skopos examples/demo-session.jsonl"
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

# Edit input as JSON
Down
Down
Sleep 1.8s

# Bash with a secret redacted in the command
Down
Sleep 1.8s

# git diff, highlighted
Down
Sleep 2.2s

# force-push blocked by the permission classifier
Down
Down
Sleep 2.5s

Down
Sleep 1.5s
