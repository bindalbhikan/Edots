#!/usr/bin/env sh
# Linux (a PC, server or VPS): install the agent in a virtualenv and run it as a systemd user
# service that starts at boot and restarts when it stops.
#   cd <the folder with agent.toml and .env>
#   sh <eDots>/deploy/linux/install.sh       (EDOTS_SPEC=... to install another copy)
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

mkdir -p "$HOME/.config/systemd/user"
sed "s#@DIR@#$DIR#g" "$HERE/edots.service" > "$HOME/.config/systemd/user/edots.service"
systemctl --user daemon-reload
systemctl --user enable --now edots
# keep the user's services running when nobody is logged in (a VPS)
loginctl enable-linger "$(id -un)" 2>/dev/null || echo "note: run 'sudo loginctl enable-linger $(id -un)' to start at boot without a login"
echo "running. log: journalctl --user -u edots -f   stop: systemctl --user stop edots"
