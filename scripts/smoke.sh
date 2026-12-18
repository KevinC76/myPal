#!/usr/bin/env bash
# Smoke test for the compose stack: ChironDB (SQL, vector, hybrid) and Meridian
# (account → org → project → key → models → chat → embeddings).
#
#   docker compose up -d && scripts/smoke.sh
#
# Remote host (e.g. a Linux server over a tunnel/VPN):
#   CHIRONDB_URL=http://host:7401 MERIDIAN_URL=http://host:8000 scripts/smoke.sh
#
# Creates a throwaway Meridian account and a throwaway ChironDB collection/table on every run.
# Prints no secrets.
set -euo pipefail

C=${CHIRONDB_URL:-http://127.0.0.1:7401}
M=${MERIDIAN_URL:-http://127.0.0.1:8000}
RUN=$(date +%s)
pass=0; fail=0

ok()  { echo "PASS  $1"; pass=$((pass + 1)); }
bad() { echo "FAIL  $1: $2"; fail=$((fail + 1)); }
# check NAME EXPECTED_HTTP_CODE curl-args...  → body in $BODY
check() {
  local name=$1 want=$2; shift 2
  local out; out=$(curl -s -w $'\n%{http_code}' "$@" || true)
  BODY=${out%$'\n'*}; local code=${out##*$'\n'}
  if [ "$code" = "$want" ]; then ok "$name"; else bad "$name" "HTTP $code ${BODY:0:200}"; fi
}
json() { python3 -c "import sys,json; d=json.load(sys.stdin); print($1)"; }
J='content-type: application/json'

echo "== ChironDB $C"
check "chirondb health" 200 "$C/health"
echo "      version: $(curl -s "$C/health" | json 'd.get("version","?")' 2>/dev/null || echo '?')"

T="smoke_$RUN"
check "sql create table" 200 -X POST "$C/v1/sql" -H "$J" \
  -d "{\"statements\":[{\"sql\":\"CREATE TABLE $T (id INTEGER PRIMARY KEY, original TEXT, correction TEXT)\",\"parameters\":[]}]}"
check "sql insert" 200 -X POST "$C/v1/sql" -H "$J" \
  -d "{\"statements\":[{\"sql\":\"INSERT INTO $T (id, original, correction) VALUES (\$1, \$2, \$3)\",\"parameters\":[{\"type\":\"integer\",\"value\":1},{\"type\":\"text\",\"value\":\"She go\"},{\"type\":\"text\",\"value\":\"She went\"}]}]}"
check "sql select" 200 -X POST "$C/v1/sql" -H "$J" \
  -d "{\"statements\":[{\"sql\":\"SELECT correction FROM $T WHERE id = 1\",\"parameters\":[]}]}"
case $BODY in *"She went"*) ok "sql select returns row" ;; *) bad "sql select returns row" "${BODY:0:200}" ;; esac

COL="smoke_$RUN"
check "vector create collection" 200 -X POST "$C/v1/collections" -H "$J" \
  -d "{\"name\":\"$COL\",\"vector_dim\":3,\"metric\":\"cosine\",\"shards\":1,\"replicas\":1}"
check "vector upsert" 200 -X PUT "$C/v1/collections/$COL/points" -H "$J" -d '{"points":[
  {"id":"tense","vector":[1,0,0],"sparse_vector":{"indices":[1],"values":[1.0]},"payload":{"category":"tense"}},
  {"id":"article","vector":[0,0,1],"sparse_vector":{"indices":[2],"values":[1.0]},"payload":{"category":"article"}}],"wait":true}'
check "vector search" 200 -X POST "$C/v1/collections/$COL/search" -H "$J" -d '{"vector":[0.9,0.1,0],"k":1,"with_payload":true}'
case $BODY in *tense*) ok "vector search nearest is correct" ;; *) bad "vector search nearest is correct" "${BODY:0:200}" ;; esac
check "hybrid search" 200 -X POST "$C/v1/collections/$COL/hybrid_search" -H "$J" \
  -d '{"vector":[0,0,1],"sparse_vector":{"indices":[2],"values":[1.0]},"k":1,"fusion":"rrf"}'
case $BODY in *article*) ok "hybrid search top hit is correct" ;; *) bad "hybrid search top hit is correct" "${BODY:0:200}" ;; esac

echo "== Meridian $M"
check "meridian health" 200 "$M/health"
EMAIL="smoke-$RUN@example.com"; PASS="Smoke-$(openssl rand -hex 12)-A1!"
check "register" 200 -X POST "$M/v1/auth/register" -H "$J" \
  -d "{\"email\":\"$EMAIL\",\"username\":\"smoke$RUN\",\"password\":\"$PASS\"}"
check "login" 200 -X POST "$M/v1/auth/login" -H "$J" -d "{\"email\":\"$EMAIL\",\"password\":\"$PASS\"}"
TOKEN=$(echo "$BODY" | json 'd["token"]')
check "create org" 201 -X POST "$M/v1/orgs" -H "authorization: Bearer $TOKEN" -H "$J" -d '{"name":"smoke"}'
ORG=$(echo "$BODY" | json 'd["id"]')
check "create project" 201 -X POST "$M/v1/orgs/$ORG/projects" -H "authorization: Bearer $TOKEN" -H "$J" -d '{"name":"writing-assistant"}'
PROJECT=$(echo "$BODY" | json 'd["id"]')
check "create project key" 200 -X POST "$M/v1/api/keys" -H "authorization: Bearer $TOKEN" -H "$J" \
  -d "{\"name\":\"smoke\",\"project_id\":\"$PROJECT\"}"
KEY=$(echo "$BODY" | json 'd["api_key"]')
check "set project budget" 200 -X PATCH "$M/v1/project/settings" -H "x-api-key: $KEY" -H "$J" -d '{"budget_monthly":5}'
check "list models" 200 "$M/v1/models" -H "x-api-key: $KEY"
check "chat completion" 200 -X POST "$M/v1/chat/completions" -H "x-api-key: $KEY" -H "$J" \
  -d '{"model":"gpt-4o-mini","messages":[{"role":"user","content":"Find grammar mistakes: She go to school yesterday."}]}'
echo "      answer: $(echo "$BODY" | json 'd["choices"][0]["message"]["content"][:80]' 2>/dev/null || echo '?')"
check "embeddings" 200 -X POST "$M/v1/embeddings" -H "x-api-key: $KEY" -H "$J" \
  -d '{"model":"text-embedding-3-small","input":"She go to school yesterday."}'
echo "      dimensions: $(echo "$BODY" | json 'len(d["data"][0]["embedding"])' 2>/dev/null || echo '?')"

echo "== $pass passed, $fail failed"
[ "$fail" -eq 0 ]
