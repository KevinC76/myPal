#!/usr/bin/env bash
# End-to-end test of the background agent (F1, F2, F4 from the card) against TextEdit.
#
#   cargo build && scripts/agent-e2e.sh
#
# Needs: the stack up and `mypal init` done, macOS Accessibility permission for the app running
# this script (Terminal, or Claude), and a model that catches the sample mistakes.
# Opens a scratch TextEdit document, pins the agent to TextEdit (MYPAL_WATCH_PID), types through
# Accessibility, and drives the correction card over the agent API. Writes to the same ChironDB as
# normal use (a few mistakes are recorded).
set -uo pipefail
cd "$(dirname "$0")/.."
PORT=${MYPAL_TEST_PORT:-7419}
A="http://127.0.0.1:$PORT"
pass=0; fail=0
ok()  { echo "PASS  $1"; pass=$((pass + 1)); }
bad() { echo "FAIL  $1: $2"; fail=$((fail + 1)); }
ax()  { swift tests/ax.swift "$@" 2>/dev/null; }

doc=$(mktemp -d)/mypal-e2e.txt; : > "$doc"
open -a TextEdit "$doc"; sleep 2
pid=$(pgrep -x TextEdit | head -1)
[ -n "$pid" ] || { echo "TextEdit did not start"; exit 1; }

MYPAL_WATCH_PID=$pid MYPAL_PORT=$PORT MYPAL_HEADLESS=0 MYPAL_DEBUG=${MYPAL_DEBUG:-} target/debug/mypal-agent 2>"${AGENT_LOG:-/dev/null}" &
agent=$!
trap 'kill $agent 2>/dev/null' EXIT
TOKEN_FILE="${MYPAL_HOME:-$HOME/Library/Application Support/mypal}/api-token"
for _ in $(seq 1 20); do [ -s "$TOKEN_FILE" ] && curl -s "$A/" >/dev/null && break; sleep 0.5; done
T=$(cat "$TOKEN_FILE")
get() { curl -s -H "x-mypal-token: $T" "$A$1"; }
act() { curl -s -H "x-mypal-token: $T" -H 'content-type: application/json' "$A/api/agent/act" -d "$1" >/dev/null; }
field() { python3 -c "import sys,json; d=json.load(sys.stdin); print($1)"; }
wait_marks() {  # wait until a mark for $1 shows up; prints its index
  for _ in $(seq 1 40); do
    i=$(get /api/agent | field "next((i for i,m in enumerate(d.get('marks',[])) if m['original']=='$1'), '')")
    [ -n "$i" ] && { echo "$i"; return 0; }
    sleep 0.5
  done
  return 1
}

sleep 2
# A pattern the user marked "not a mistake" is never underlined: say so, since the steps below rely on them.
sup=$(get "/api/patterns?all=true" | field "', '.join(p['label'] for p in d if p['suppressed'])")
[ -n "$sup" ] && echo "NOTE  suppressed by the user (not underlined): $sup"
[ "$(get /api/agent | field 'd.get("trusted")')" = "True" ] && ok "agent has Accessibility access" || bad "agent has Accessibility access" "grant it to this terminal"

# F1: underline + Accept replaces exactly that range
ax type "$pid" "He have a big house. "
if i=$(wait_marks have); then
  ok "mistake underlined (have -> has)"
  rect=$(get /api/agent | field "d['marks'][$i]['rect']")
  [ "$rect" != "None" ] && ok "underline has screen bounds ($rect)" || bad "underline has screen bounds" "none"
  act "{\"action\":\"open\",\"index\":$i}"; sleep 0.6
  [ "$(get /api/agent | field 'd["card_open"]')" = "True" ] && ok "card opens" || bad "card opens" "closed"
  act '{"action":"accept"}'; sleep 1
  case "$(ax read "$pid")" in *"He has a big house."*) ok "Accept replaced the range" ;; *) bad "Accept replaced the range" "$(ax read "$pid")" ;; esac
  ax type "$pid" "Done."; sleep 0.3
  case "$(ax read "$pid")" in *"house. Done."*) ok "caret restored after Accept" ;; *) bad "caret restored after Accept" "$(ax read "$pid")" ;; esac
else
  bad "mistake underlined (have -> has)" "no mark"
fi

# F1-AC6: Dismiss is recorded
ax type "$pid" " They was very happy. "
if i=$(wait_marks was); then
  act "{\"action\":\"open\",\"index\":$i}"; sleep 0.6; act '{"action":"dismiss"}'; sleep 2
  id=$(get "/api/mistakes?limit=5" | field "next((m['id'] for m in d if m['original']=='was' and m['outcome']=='dismissed'), '')")
  [ -n "$id" ] && ok "Dismiss recorded" || bad "Dismiss recorded" "no dismissed row"
  # A dismissal hides that pair from future checks; remove it so the test can run again.
  [ -n "$id" ] && curl -s -H "x-mypal-token: $T" -H 'content-type: application/json' "$A/api/delete" -d "{\"kind\":\"mistake\",\"id\":\"$id\"}" >/dev/null
else
  bad "second mistake underlined (was -> were)" "no mark"
fi

# F4 from the card: Improve, then pick a rewrite
ax type "$pid" "I wants to explain you the plan. "
if i=$(wait_marks wants); then
  act "{\"action\":\"open\",\"index\":$i}"; sleep 0.6; act '{"action":"improve"}'
  rw=""
  for _ in $(seq 1 40); do rw=$(get /api/agent | field "(d.get('rewrites') or [''])[0]"); [ -n "$rw" ] && break; sleep 0.5; done
  if [ -n "$rw" ]; then
    ok "Improve offers rewrites"
    act '{"action":"pick","index":0}'; sleep 1
    case "$(ax read "$pid")" in *"$rw"*) ok "picked rewrite replaced the sentence" ;; *) bad "picked rewrite replaced the sentence" "$(ax read "$pid")" ;; esac
  else
    bad "Improve offers rewrites" "none"
  fi
else
  bad "third mistake underlined (wants -> want)" "no mark"
fi

# F1-AC6: two Accepts in one sentence; the second mark survives the first edit (its sentence and
# offset move with it).
S="He go to two school."
ax type "$pid" "$S "
n=0
for _ in $(seq 1 40); do
  n=$(get /api/agent | field "sum(1 for m in d.get('marks',[]) if m['sentence']=='$S')")
  [ "$n" -ge 2 ] && break; sleep 0.5
done
if [ "$n" -ge 2 ]; then
  chips=$(get /api/agent | field "sum(1 for m in d['marks'] if m['sentence']=='$S' and m.get('chip'))")
  [ "$chips" -ge 2 ] && ok "each underline has a suggestion chip" || bad "each underline has a suggestion chip" "$chips chips"
  for _ in 1 2; do
    i=$(get /api/agent | field "next((i for i,m in enumerate(d['marks']) if m['original'] in ('go','school')), '')")
    [ -n "$i" ] || break
    act "{\"action\":\"open\",\"index\":$i}"; sleep 0.6; act '{"action":"accept"}'; sleep 1
  done
  case "$(ax read "$pid")" in *"He goes to two schools."*) ok "two Accepts in one sentence" ;; *) bad "two Accepts in one sentence" "$(ax read "$pid")" ;; esac
else
  bad "two Accepts in one sentence" "the model marked $n of the two"
fi

# F2: the accepted mistake is in memory with the source app
app=$(get "/api/mistakes?limit=20" | field "next((m['app'] for m in d if m['original']=='have' and m['outcome']=='accepted'), '')")
[ "$app" = "com.apple.TextEdit" ] && ok "accepted mistake stored with source app" || bad "accepted mistake stored with source app" "app=$app"

echo "== $pass passed, $fail failed"
[ "$fail" -eq 0 ]
