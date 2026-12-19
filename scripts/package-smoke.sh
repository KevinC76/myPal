#!/usr/bin/env bash
# Packaging smoke: the agent starts the ChironDB bundled next to it, reuses one that answers,
# restarts it when it dies, stops only the one it started, and never replaces one it did not start.
#
#   scripts/build-chirondb.sh && cargo build -p mypal-agent && scripts/package-smoke.sh target/debug target/chirondb/bin
#
# AGENT_DIR holds mypal-agent[.exe], CHIRONDB_DIR (default AGENT_DIR) chirondb[.exe]. Both are
# copied into the temp dir and run from there: a chirondb left next to a dev agent would make it
# start its own ChironDB whenever Docker's 7401 is down. Runs on macOS and Git Bash (Windows).
# Uses a temp MYPAL_HOME, ChironDB on 7431 (gRPC 7441, wire 7442) and agents on 7433/7434 only;
# it never touches another ChironDB (e.g. Docker on 7401): kills match the temp dir only.
set -uo pipefail

DIR=${1:?usage: scripts/package-smoke.sh AGENT_DIR [CHIRONDB_DIR]}
CDIR=${2:-$DIR}
EXE=; WIN=; case $(uname -s) in MINGW* | MSYS* | CYGWIN*) EXE=.exe; WIN=1 ;; esac
[ -f "$DIR/mypal-agent$EXE" ] && [ -f "$CDIR/chirondb$EXE" ] || { echo "FAIL: need $DIR/mypal-agent$EXE and $CDIR/chirondb$EXE"; exit 1; }

TMP=$(mktemp -d)
TAG=$(basename "$TMP") # unique: only this run's processes have it in their command line
mkdir "$TMP/bin" && cp "$DIR/mypal-agent$EXE" "$CDIR/chirondb$EXE" "$TMP/bin/"
AGENT="$TMP/bin/mypal-agent$EXE"
HOME_DIR="$TMP/my pal"
[ -n "$WIN" ] && HOME_DIR="$(cygpath -m "$TMP")/my pal" # native Windows path for the agent
mkdir -p "$TMP/my pal"
printf '%s' '{"chirondb_url":"http://127.0.0.1:7431","meridian_url":"http://127.0.0.1:1"}' > "$TMP/my pal/config.json"
export MYPAL_HOME="$HOME_DIR" MYPAL_HEADLESS=1
C=http://127.0.0.1:7431
J='content-type: application/json'
STEPS=6; pass=0; PIDS=()

# PIDs of the ChironDB started for this run (its path is in the temp dir; agents excluded).
chiron_pids() {
  if [ -n "$WIN" ]; then
    powershell -NoProfile -Command "Get-CimInstance Win32_Process -Filter \"Name='chirondb.exe'\" | Where-Object { \$_.CommandLine -like '*$TAG*' } | ForEach-Object { \$_.ProcessId }" | tr -d '\r'
  else
    pgrep -f -- "$TAG/bin/chirondb" || true
  fi
}
kill_chiron() {
  for p in $(chiron_pids); do
    if [ -n "$WIN" ]; then taskkill //F //PID "$p" >/dev/null; else kill -9 "$p"; fi
  done
}
cleanup() {
  for p in "${PIDS[@]}"; do kill "$p" 2>/dev/null; done
  sleep 1; kill_chiron 2>/dev/null; sleep 1
  rm -rf "$TMP"
}
trap cleanup EXIT

fail() {
  echo "FAIL step $1: $2"
  for f in "$TMP"/agent-*.log "$TMP/my pal/chirondb.log"; do [ -f "$f" ] && { echo "--- $f"; tail -20 "$f"; }; done
  echo "PASS $pass/$STEPS"
  exit 1
}

start_agent() { # PORT → waits for /api/status, sets TOKEN
  MYPAL_PORT=$1 "$AGENT" > "$TMP/agent-$1.log" 2>&1 &
  PIDS+=($!)
  for _ in $(seq 1 120); do
    TOKEN=$(cat "$TMP/my pal/api-token" 2>/dev/null) &&
      curl -sf -H "x-mypal-token: $TOKEN" "http://127.0.0.1:$1/api/status" >/dev/null && return 0
    sleep 0.5
  done
  return 1
}
status() { curl -s -H "x-mypal-token: $TOKEN" "http://127.0.0.1:$1/api/status"; }
# ok_of JSON KEY → true/false of the flat object at KEY (keys are sorted, objects are flat).
ok_of() { grep -o "\"$2\":{[^}]*}" <<<"$1" | grep -o '"ok":[a-z]*' | cut -d: -f2; }
sql() { curl -sf -X POST "$C/v1/sql" -H "$J" -d "{\"statements\":[{\"sql\":\"$1\",\"parameters\":[]}]}"; }
shutdown() { curl -sf -X POST -H "x-mypal-token: $TOKEN" "http://127.0.0.1:$1/api/shutdown"; }
gone() { for _ in $(seq 1 40); do curl -s -o /dev/null "$1" || return 0; sleep 0.25; done; return 1; }

# (a) the agent starts the bundled ChironDB.
start_agent 7433 || fail a "agent on 7433 did not answer /api/status"
S=$(status 7433)
[ "$(ok_of "$S" chirondb)" = true ] && [ "$(ok_of "$S" llm)" = false ] || fail a "want chirondb.ok=true llm.ok=false, got ${S:0:300}"
# A brand-new store with no AI provider yet: every list view must load, not "table does not exist".
for p in mistakes patterns goals; do
  R=
  for _ in $(seq 1 20); do R=$(curl -s -H "x-mypal-token: $TOKEN" "http://127.0.0.1:7433/api/$p"); [ "$R" = "[]" ] && break; sleep 0.5; done
  [ "$R" = "[]" ] || fail a "GET /api/$p on a new store: ${R:0:200}"
done
echo "ok a: agent started ChironDB (chirondb.ok=true, llm.ok=false); new store lists load"; pass=$((pass + 1))

# (b) write and read a row through ChironDB's SQL API.
sql "CREATE TABLE pkg_smoke (id INTEGER PRIMARY KEY, word TEXT)" >/dev/null || fail b "create table"
sql "INSERT INTO pkg_smoke (id, word) VALUES (1, 'kept')" >/dev/null || fail b "insert"
case $(sql "SELECT word FROM pkg_smoke WHERE id = 1") in *kept*) ;; *) fail b "row not read back" ;; esac
echo "ok b: row written and read back"; pass=$((pass + 1))

# (c) a second agent reuses the running ChironDB, and its shutdown leaves it running.
start_agent 7434 || fail c "agent on 7434 did not answer /api/status"
n=$(chiron_pids | wc -l | tr -d ' ')
[ "$n" = 1 ] || fail c "want exactly 1 chirondb process, got $n"
shutdown 7434 >/dev/null || fail c "shutdown 7434"
gone http://127.0.0.1:7434/ || fail c "agent on 7434 still answers"
[ "$(ok_of "$(status 7433)" chirondb)" = true ] || fail c "ChironDB stopped by an agent that did not start it"
echo "ok c: second agent reused ChironDB (1 process) and left it running"; pass=$((pass + 1))

# (d) a killed ChironDB comes back through the health loop.
kill_chiron
gone "$C/health" || fail d "ChironDB still answers after kill"
for _ in $(seq 1 40); do
  [ "$(ok_of "$(status 7433)" chirondb)" = true ] && break
  sleep 0.5
done
[ "$(ok_of "$(status 7433)" chirondb)" = true ] || fail d "ChironDB not back within 20 s"
echo "ok d: killed ChironDB restarted"; pass=$((pass + 1))

# (e) shutdown stops the ChironDB the agent started; the data survives a restart.
shutdown 7433 >/dev/null || fail e "shutdown 7433"
gone "$C/health" || fail e "7431 still answers after shutdown"
gone http://127.0.0.1:7433/ || fail e "agent on 7433 still answers"
printf '%s' '{"chirondb_url":"http://127.0.0.1:7431","meridian_url":"http://127.0.0.1:1","embed_dim":4}' > "$TMP/my pal/config.json"
start_agent 7433 || fail e "agent did not start again"
# Embedding size known (set up earlier) but an empty vector store: the collections come back too.
for _ in $(seq 1 20); do COLS=$(curl -s "$C/v1/collections"); case $COLS in *patterns*) break ;; esac; sleep 0.5; done
case $COLS in *patterns*) ;; *) fail e "collections not created: ${COLS:0:200}" ;; esac
case $(sql "SELECT word FROM pkg_smoke WHERE id = 1") in *kept*) ;; *) fail e "row from (b) lost after restart" ;; esac
shutdown 7433 >/dev/null
gone "$C/health" || fail e "7431 still answers after final shutdown"
gone http://127.0.0.1:7433/ || fail e "agent on 7433 still answers after final shutdown"
echo "ok e: shutdown stopped ChironDB; row kept across restart"; pass=$((pass + 1))

# (f) a ChironDB the agent did not start (Docker's, say) that goes down is not replaced: the agent
# must not take its port with an empty store of its own.
EXT="$TMP/ext"; [ -n "$WIN" ] && EXT="$(cygpath -m "$TMP")/ext"
"$TMP/bin/chirondb$EXE" --listen-http 127.0.0.1:7431 --listen-grpc 127.0.0.1:7441 --listen-wire 127.0.0.1:7442 \
  --data-dir "$EXT" > "$TMP/ext.log" 2>&1 &
PIDS+=($!)
for _ in $(seq 1 80); do curl -sf -o /dev/null "$C/health" && break; sleep 0.25; done
curl -sf -o /dev/null "$C/health" || fail f "external ChironDB did not answer"
start_agent 7433 || fail f "agent did not start next to the external ChironDB"
[ "$(ok_of "$(status 7433)" chirondb)" = true ] || fail f "agent does not see the external ChironDB"
kill_chiron
gone "$C/health" || fail f "external ChironDB still answers after kill"
sleep 12 # more than two 5 s health ticks
n=$(chiron_pids | wc -l | tr -d ' ')
[ "$n" = 0 ] || fail f "agent started its own ChironDB ($n process) after the external one died"
[ "$(ok_of "$(status 7433)" chirondb)" = false ] || fail f "want chirondb.ok=false, got $(status 7433 | head -c 300)"
shutdown 7433 >/dev/null
gone http://127.0.0.1:7433/ || fail f "agent on 7433 still answers"
echo "ok f: agent left a ChironDB it did not start down (no process of its own, chirondb.ok=false)"; pass=$((pass + 1))

echo "PASS $pass/$STEPS"
