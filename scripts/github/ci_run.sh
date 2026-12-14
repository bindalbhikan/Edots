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
export ULTRON_OUTPUT="$PWD/output"     # the bots write here; it is packed and encrypted below (ultron/core/paths.py)
# phase 0 of the Rust plan (rust/docs/phase-0.md): wall time, CPU time and peak memory of the run, numbers only,
# printed in the public log by scripts/github/measure_run.py
MEASURE="${RUNNER_TEMP:-/tmp}/ultron-measure.txt"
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
if [ -n "${ARTIFACT_KEY:-}" ]; then
  tar -czf - output | openssl enc -aes-256-cbc -pbkdf2 -iter 200000 -salt -pass env:ARTIFACT_KEY \
    -out secure/output.tar.gz.enc
else
  echo "ARTIFACT_KEY not set: the output is not kept"
fi
rm -rf output
exit $status
