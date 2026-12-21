#!/usr/bin/env sh
# macOS: install the agent in a virtualenv and run it as a launchd agent that starts at login and
# restarts when it stops.
#   cd <the folder with agent.toml and .env>
#   sh <eDots>/deploy/macos/install.sh       (EDOTS_SPEC=... to install another copy)
set -eu
DIR=$(pwd)
HERE=$(cd "$(dirname "$0")" && pwd)          # this script's folder in the eDots checkout
ROOT=$(cd "$HERE/../.." && pwd)               # the eDots checkout itself
[ -f agent.toml ] || { echo "run this in the folder that holds agent.toml"; exit 1; }
[ -f .env ] || echo "note: no .env here yet - put the secrets in $DIR/.env (see eDots's README.md)"

# uv (docs/libraries/02-uv.md) when it is installed, else pip
if command -v uv >/dev/null 2>&1; then
  uv venv -q .venv
  uv pip install -q --python .venv/bin/python "${EDOTS_SPEC:-$ROOT[full]}"
else
  python3 -m venv .venv
  .venv/bin/pip install --upgrade pip >/dev/null
  .venv/bin/pip install "${EDOTS_SPEC:-$ROOT[full]}"
fi
.venv/bin/edots-py check

PLIST="$HOME/Library/LaunchAgents/com.bindal.edots.plist"
mkdir -p "$HOME/Library/LaunchAgents" "$DIR/output"
sed "s#@DIR@#$DIR#g" "$HERE/com.bindal.edots.plist" > "$PLIST"
launchctl unload "$PLIST" 2>/dev/null || true
launchctl load -w "$PLIST"
echo "running. log: tail -f $DIR/output/edots.log   stop: launchctl unload $PLIST"
