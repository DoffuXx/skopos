# Records docs/gruvbox.png: the same demo session with --theme gruvbox.
# Run from the repo root after `cargo build --release`:  vhs examples/gruvbox.tape
# vhs insists on a GIF; only the screenshot is kept (rm docs/gruvbox.gif).
Output docs/gruvbox.gif

Set FontFamily "JetBrains Mono"
Set FontSize 15
Set Width 1280
Set Height 680
Set Padding 14
Set Theme "GruvboxDark"
Set WindowBar Colorful
Set TypingSpeed 0

Hide
Type "./target/release/skopos --theme gruvbox examples/demo-session.jsonl"
Enter
Sleep 1s
Show

Sleep 1s
Type "g"
Down
Down
Down
Down
Down
Down
Sleep 1.2s
Screenshot docs/gruvbox.png
Sleep 300ms
