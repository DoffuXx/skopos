#!/bin/sh
# Stands in for `claude -p` so the demo recording and tests need no network or login.
# Use it with:  SKOPOS_CLAUDE=examples/fake-claude.sh skopos examples/demo-session.jsonl
cat > /dev/null
sleep 1
cat <<'EOF'
The permission classifier blocked `git push --force` because a force-push rewrites shared history.

| Option | Effect |
|---|---|
| `git push` | adds your commit on top of the remote branch |
| `git push --force-with-lease` | overwrites the remote, but only if nobody else pushed |

Try the plain push first.
EOF
