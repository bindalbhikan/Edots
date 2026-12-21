#!/usr/bin/env bash
# Runs one bot in GitHub Actions without anything of its output in the public run log:
#   bash scripts/github/ci_run.sh <bot> [options]          (same arguments as python run.py)
#
# The repository is public, so its Actions logs and artifacts are readable by anyone. The bot's
# log and its output/ folder are packed and encrypted with the ARTIFACT_KEY secret into
# secure/output.tar.gz.enc (the only file uploaded as the run's artifact); the public log shows
# only the exit code. Read a run's output with:  python scripts/github/run_output.py <run id>
# Failures still reach Telegram from the bot itself. RUN_TIMEOUT (e.g. 140m), set below the job's
# timeout-minutes, stops the bot first so a run that takes too long still leaves its log.
set -u
mkdir -p output secure
export EDOTS_OUTPUT="$PWD/output"     # the bots write here; it is packed and encrypted below (edots/core/paths.py)
# phase 0 of the Rust plan (rust/docs/phase-0.md): wall time, CPU time and peak memory of the run, numbers only,
# printed in the public log by scripts/github/measure_run.py
MEASURE="${RUNNER_TEMP:-/tmp}/edots-measure.txt"
rm -f "$MEASURE"
# Which engine runs this bot (rust/docs/production.md): scripts/github/engine.conf, a line overridden by the repo variable
# RUST_ENGINE ("stock=python,inv-push=rust"). python = Python only; rehearse = Python runs it, then the Rust run does the
# same with nothing sent and compares; rust = the Rust run is production, Python runs only when Rust stops before
# sending anything (exit 3) or has no Rust run for these arguments (exit 2).
engine_of() {
  local bot=$1 mode=python line k v pair
  if [ -f scripts/github/engine.conf ]; then
    while IFS= read -r line || [ -n "$line" ]; do
      line=${line%%#*}
      case "$line" in *=*) ;; *) continue ;; esac
      k=$(echo "${line%%=*}" | xargs); v=$(echo "${line#*=}" | xargs)
      [ "$k" = "$bot" ] && mode=$v
    done < scripts/github/engine.conf
  fi
  local IFS=,
  for pair in ${RUST_ENGINE:-}; do
    case "$pair" in *=*) ;; *) continue ;; esac
    k=$(echo "${pair%%=*}" | xargs); v=$(echo "${pair#*=}" | xargs)
    [ "$k" = "$1" ] && mode=$v
  done
  echo "$mode"
}
# shadow = off in engine.conf (owner, 21 Dec 2026: everything on Python): no Rust shadow, rehearsal or replay runs
if [ "$(engine_of shadow)" = off ]; then
  unset EDOTS_RUST
fi
engine=$(engine_of "$1")
rust_title=""
if [ -n "${EDOTS_RUST:-}" ] && [ -x "$EDOTS_RUST" ]; then
  rust_title=$("$EDOTS_RUST" run-title "$1" 2>/dev/null) || rust_title=""
fi
[ "$engine" != python ] && [ -z "$rust_title" ] && echo "engine $engine for $1, but no Rust run in this binary: Python runs it"
# Replay (rust/docs/production.md): REPLAY_RUN=<run id of an earlier run of this bot> runs no Python and sends nothing.
# It takes the Python answers that run recorded (its encrypted output/shadow folders), then runs only the Rust
# rehearsal against them, so a fix can be checked on the same day without a second Telegram message or portal write.
# The rehearsal reads the same saved reports the earlier run read; live portal data may have moved since.
if [ -n "${REPLAY_RUN:-}" ]; then
  if [ -z "$rust_title" ] || [ -z "${ARTIFACT_KEY:-}" ]; then
    echo "replay of $1: no Rust run in this binary or no ARTIFACT_KEY"; exit 1
  fi
  art=$(gh api "repos/$GITHUB_REPOSITORY/actions/runs/$REPLAY_RUN/artifacts" --jq '.artifacts[0].id' 2>/dev/null)
  if [ -z "$art" ]; then echo "replay of $1: run $REPLAY_RUN kept no output"; exit 1; fi
  tmp="${RUNNER_TEMP:-/tmp}/replay"; rm -rf "$tmp"; mkdir -p "$tmp"
  gh api "repos/$GITHUB_REPOSITORY/actions/artifacts/$art/zip" > "$tmp/a.zip" && (cd "$tmp" && unzip -q a.zip)
  openssl enc -d -aes-256-cbc -pbkdf2 -iter 200000 -pass env:ARTIFACT_KEY -in "$tmp/output.tar.gz.enc" \
    | tar -xzf - -C "$tmp" || { echo "replay of $1: the output of run $REPLAY_RUN could not be read"; exit 1; }
  # the whole recorded output (the Python run's files are what the rehearsal compares its own with), not its logs
  rm -f "$tmp"/output/run.log "$tmp"/output/rust-rehearsal.log
  cp -r "$tmp/output/." output/
  rm -rf "$tmp"
  EDOTS_RUST_LIVE=1 timeout -k 30 "${REHEARSAL_TIMEOUT:-25m}" "$EDOTS_RUST" run "$@" --rehearse > output/rust-rehearsal.log 2>&1
  echo "rust replay $1 of run $REPLAY_RUN finished with exit code $? (0 = ran, other = failed or stopped; details encrypted)"
  grep -E '^rehearsal ' output/rust-rehearsal.log || true
  tar -czf - output | openssl enc -aes-256-cbc -pbkdf2 -iter 200000 -salt -pass env:ARTIFACT_KEY -out secure/output.tar.gz.enc
  rm -rf output
  exit 0
fi
status=""
if [ "$engine" = rust ] && [ -n "$rust_title" ]; then
  started=$(date '+%Y-%m-%d %H:%M:%S')
  if [ -n "${RUN_TIMEOUT:-}" ]; then
    EDOTS_RUST_LIVE=1 python scripts/github/measure_run.py "$MEASURE" timeout -k 60 "$RUN_TIMEOUT" "$EDOTS_RUST" run "$@" > output/run.log 2>&1
  else
    EDOTS_RUST_LIVE=1 python scripts/github/measure_run.py "$MEASURE" "$EDOTS_RUST" run "$@" > output/run.log 2>&1
  fi
  status=$?
  [ -s "$MEASURE" ] && cat "$MEASURE"
  echo "rust run $1 finished with exit code $status (engine rust; log and output: encrypted artifact)"
  if [ "$status" = 2 ] || [ "$status" = 3 ]; then
    echo "rust run $1 sent nothing (exit $status): the Python bot runs it"
    mv output/run.log output/rust-run.log
    status=""
  elif [ "${RUN_MODE:-}" = github-actions ] && [ "${HYPERLOG:-1}" != 0 ]; then
    EDOTS_RUST_LIVE=1 "$EDOTS_RUST" hyperlog --title "$rust_title" --code "$status" --started "$started" output/run.log
  fi
fi
if [ -z "$status" ]; then
  rm -f "$MEASURE"
  if [ -n "${RUN_TIMEOUT:-}" ]; then
    python scripts/github/measure_run.py "$MEASURE" timeout -k 60 "$RUN_TIMEOUT" python run.py "$@" > output/run.log 2>&1
  else
    python scripts/github/measure_run.py "$MEASURE" python run.py "$@" > output/run.log 2>&1
  fi
  status=$?
  [ -s "$MEASURE" ] && cat "$MEASURE"
  [ "$status" = 124 ] && echo "run.py $1 stopped after RUN_TIMEOUT=$RUN_TIMEOUT" | tee -a output/run.log
  echo "run.py $1 finished with exit code $status (log and output: encrypted artifact)"
fi
# Rehearsal: the Rust run of the same job right after Python's, every outward step held back (no push, no Telegram,
# no upload); it compares what it would have sent with what this Python run recorded. Never changes the exit code;
# the public log gets only check names and same / differs.
if [ "$engine" = rehearse ] && [ -n "$rust_title" ]; then
  EDOTS_RUST_LIVE=1 timeout -k 30 "${REHEARSAL_TIMEOUT:-25m}" "$EDOTS_RUST" run "$@" --rehearse > output/rust-rehearsal.log 2>&1
  echo "rust rehearsal $1 finished with exit code $? (0 = ran, other = failed or stopped; details encrypted)"
  grep -E '^rehearsal ' output/rust-rehearsal.log || true
fi
# Rust shadow (rust/docs/ajio-tat.md): the prebuilt `edots-ops` (EDOTS_RUST, downloaded by the workflow) reruns the
# bot's rules on what this Python run recorded and compares the answers. It sends nothing and never changes the
# run's exit code; the public log gets counts only, the details stay in the encrypted output (shadow/diff.json).
if [ "$1" = ajio-tat ] && [ -n "${EDOTS_RUST:-}" ] && [ -x "$EDOTS_RUST" ] && [ -s output/ajio_tat/shadow/bundle.json ]; then
  shadow_args=(ajio-tat --shadow output/ajio_tat/shadow)
  [ "${AJIO_TAT_SHADOW_LIVE:-}" = 1 ] && shadow_args+=(--live)
  timeout -k 30 "${SHADOW_TIMEOUT:-15m}" "$EDOTS_RUST" "${shadow_args[@]}" 2>> output/ajio_tat/shadow/shadow.log
  echo "rust shadow finished with exit code $? (0 = same as Python, 1 = differences, other = did not finish)"
fi
# Rust shadow of the Myntra workings (rust/docs/myntra.md): every bundle a Myntra working recorded in this run
# (MYNTRA_SHADOW=1; the 9 AM reports batch runs several) is rerun by the prebuilt `edots-ops` and compared with Python.
# Same rules as above: nothing sent, exit code unchanged, counts only in the public log.
if [ -n "${EDOTS_RUST:-}" ] && [ -x "$EDOTS_RUST" ]; then
  for bundle in output/shadow/myntra-*/bundle.json; do
    [ -s "$bundle" ] || continue
    dir=$(dirname "$bundle")
    timeout -k 30 "${SHADOW_TIMEOUT:-15m}" "$EDOTS_RUST" myntra --shadow "$dir" 2>> "$dir/shadow.log"
    echo "rust shadow $(basename "$dir") finished with exit code $? (0 = same as Python, 1 = differences, other = did not finish)"
  done
fi
# The other bots' Rust shadows (rust/docs/shadows.md): a Python run with RUST_SHADOW=1 records
# output/shadow/<bot>/bundle.json; `edots-ops shadow <bot>` compares on it. Same rules: sends nothing, never changes the
# exit code, counts only in the public log.
if [ -n "${EDOTS_RUST:-}" ] && [ -x "$EDOTS_RUST" ]; then
  for bundle in output/shadow/*/bundle.json; do
    [ -s "$bundle" ] || continue
    bot=$(basename "$(dirname "$bundle")")
    case "$bot" in myntra-*) continue ;; esac
    timeout -k 30 "${SHADOW_TIMEOUT:-15m}" "$EDOTS_RUST" shadow "$bot" --dir "output/shadow/$bot" 2>> "output/shadow/$bot/shadow.log"
    echo "rust shadow $bot finished with exit code $? (0 = same as Python, 1 = differences, 2 = no shadow, other = did not finish)"
  done
fi
if [ -n "${ARTIFACT_KEY:-}" ]; then
  tar -czf - output | openssl enc -aes-256-cbc -pbkdf2 -iter 200000 -salt -pass env:ARTIFACT_KEY \
    -out secure/output.tar.gz.enc
else
  echo "ARTIFACT_KEY not set: the output is not kept"
fi
rm -rf output
exit $status
