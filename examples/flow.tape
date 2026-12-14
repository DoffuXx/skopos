# Records docs/flow-rail.png and docs/flow-ci.png from the synthetic examples/pipelines.jsonl.
# Run from the repo root after `cargo build --release`:  vhs examples/flow.tape
# vhs insists on a GIF; only the screenshots are kept (rm docs/flow.gif).
Output docs/flow.gif

Set FontFamily "JetBrains Mono"
Set FontSize 15
Set Width 1280
Set Height 600
Set Padding 14
Set Theme "Catppuccin Mocha"
Set TypingSpeed 0

Hide
Type "XDG_CONFIG_HOME=/tmp/skopos-demo-config HOME=$PWD/examples/home ./target/release/skopos $PWD/examples/pipelines.jsonl"
Enter
Sleep 1.2s
Show

# the first command: a pipeline drawn as a rail
Type "g"
Down
Sleep 800ms
Screenshot docs/flow-rail.png

# the failed CI run: a strip of steps and the log cleaned up
Down
Down
Down
Down
Sleep 800ms
Screenshot docs/flow-ci.png
