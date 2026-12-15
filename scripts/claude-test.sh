#!/usr/bin/env bash
# Acceptance test of every feature, run by Claude Code in headless mode (`claude -p`).
# Needs: the stack up, `make build app`, `mypal init` done, and the `claude` CLI signed in.
# The report lands in tests/results/claude-e2e-<timestamp>.md. Pick the Claude account with
# CLAUDE_CONFIG_DIR (e.g. CLAUDE_CONFIG_DIR=~/.claude scripts/claude-test.sh).
set -euo pipefail
cd "$(dirname "$0")/.."
export MYPAL_HOME=${MYPAL_HOME:-"$HOME/Library/Application Support/mypal"}
export MYPAL_TEST_PORT=7421
mkdir -p tests/results
out="tests/results/claude-e2e-$(date +%Y%m%d-%H%M%S).md"

MYPAL_HEADLESS=1 MYPAL_PORT=7420 target/debug/mypal-agent 2>/dev/null &
agent=$!
trap 'kill $agent 2>/dev/null' EXIT
sleep 1

claude -p "$(cat tests/claude-e2e.md)" \
  --allowedTools "Bash(target/debug/mypal:*)" "Bash(curl:*)" "Bash(scripts/smoke.sh)" \
    "Bash(scripts/agent-e2e.sh)" "Bash(scripts/diff-test.py)" "Bash(node tests/ui-e2e.mjs)" "Bash(node tests/browser-e2e.mjs)" \
    "Bash(cargo test:*)" "Bash(cat:*)" "Bash(python3:*)" "Bash(sleep:*)" "Bash(echo:*)" "Read" \
  --output-format text > "$out"
echo "report: $out"
head -3 "$out"
