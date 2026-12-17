#!/usr/bin/env bash
# Seed about 30 demo mistakes (English and Indonesian) so Mistakes shows ranked patterns and Goals
# has material. Each sentence goes through the real check (`mypal check --record accepted`), so the
# model decides the spans; a good model (Gemini) flags nearly all of them.
#
#   MYPAL_DEMO=1 MYPAL_HOME=~/mypal-demo scripts/demo-seed.sh
#
# Safety: it refuses to run without MYPAL_DEMO=1 and without MYPAL_HOME. MYPAL_HOME separates the
# config, token and queue only; the mistakes live in ChironDB. So it also refuses when that home
# points at the bundled ChironDB (127.0.0.1:7401), where your real data is, unless
# MYPAL_DEMO_SHARED_DB=1. See docs/demo.md for a separate demo ChironDB on port 7402.
set -euo pipefail

cd "$(dirname "$0")/.."
MYPAL=target/debug/mypal

die() { echo "demo-seed: $*" >&2; exit 1; }

[ "${MYPAL_DEMO:-}" = "1" ] || die "refusing to run: set MYPAL_DEMO=1 (this writes demo mistakes)"
[ -n "${MYPAL_HOME:-}" ] || die "refusing to run: set MYPAL_HOME to a demo folder, e.g. MYPAL_HOME=~/mypal-demo"
[ -x "$MYPAL" ] || die "$MYPAL not found: run cargo build -p mypal-core first"

field() { python3 -c "import json,sys; d=json.load(sys.stdin); print($1)"; }

db=$("$MYPAL" config show | field 'd["chirondb_url"]')
case "$db" in
  *127.0.0.1:7401* | *localhost:7401*)
    [ "${MYPAL_DEMO_SHARED_DB:-}" = "1" ] ||
      die "refusing to run: $MYPAL_HOME uses ChironDB $db, which holds your real data. Use a demo ChironDB (docs/demo.md) or set MYPAL_DEMO_SHARED_DB=1" ;;
esac

status=$("$MYPAL" status)
[ "$(echo "$status" | field 'd["chirondb"]["ok"] and d["meridian"]["ok"]')" = "True" ] || die "stack down: docker compose up -d"
[ "$(echo "$status" | field 'd["embed_dim"] > 0')" = "True" ] || die "not set up: run $MYPAL init with this MYPAL_HOME"
[ "$(echo "$status" | field 'd["demo_mode"]')" = "False" ] || die "Meridian answers from its mock provider: set GEMINI_API_KEY in .env, docker compose up -d meridian, then $MYPAL init"

echo "Seeding into MYPAL_HOME=$MYPAL_HOME, ChironDB $db"

# app bundle id | sentence. Patterns: English subject-verb agreement, articles, spelling;
# Indonesian "di" prefix vs preposition, "ke" and standard spelling.
SENTENCES=(
  "com.apple.TextEdit|She go to the office every morning."
  "com.google.Chrome|My brother have two dogs."
  "com.apple.Notes|He don't like coffee."
  "com.apple.TextEdit|The report need more data."
  "com.google.Chrome|My manager want the slides today."
  "com.apple.Notes|This app make my work easier."
  "com.apple.TextEdit|I bought a apple at the market."
  "com.google.Chrome|She is an teacher at my school."
  "com.apple.Notes|We had a interesting meeting today."
  "com.apple.TextEdit|He wants to be a engineer."
  "com.google.Chrome|I saw an cat outside."
  "com.apple.Notes|It was an useful tip."
  "com.apple.TextEdit|I recieved your email yesterday."
  "com.google.Chrome|We need to seperate the files."
  "com.apple.Notes|Tomorow is a holiday."
  "com.apple.TextEdit|The meeting was definately useful."
  "com.google.Chrome|I will adress the issue on Monday."
  "com.apple.Notes|Buku itu di baca oleh adik saya."
  "com.apple.TextEdit|Surat itu sudah di kirim kemarin."
  "com.google.Chrome|Saya tinggal dirumah nenek."
  "com.apple.Notes|Kami makan siang dikantor."
  "com.apple.TextEdit|Dia sedang belajar disekolah."
  "com.google.Chrome|Mobil itu di parkir di depan rumah."
  "com.apple.Notes|Tas saya ketinggalan dimeja."
  "com.apple.TextEdit|Saya pergi kepasar pagi ini."
  "com.google.Chrome|Kami berangkat kekantor jam tujuh."
  "com.apple.Notes|Dia tidak datang karna hujan."
  "com.apple.TextEdit|Resiko proyek ini cukup tinggi."
  "com.google.Chrome|Kami sedang praktek bahasa Inggris."
  "com.apple.Notes|Saya sudah merubah jadwalnya."
)

sent=0 recorded=0 queued=0 failed=0 clean=0
for row in "${SENTENCES[@]}"; do
  app=${row%%|*} text=${row#*|}
  sent=$((sent + 1))
  if out=$("$MYPAL" check "$text" --record accepted --app "$app" 2>/dev/null); then
    n=$(echo "$out" | field 'sum(1 for r in d["recorded"] if not r.get("queued"))')
    q=$(echo "$out" | field 'sum(1 for r in d["recorded"] if r.get("queued"))')
    recorded=$((recorded + n)) queued=$((queued + q))
    [ "$((n + q))" -gt 0 ] || { clean=$((clean + 1)); echo "  not flagged: $text"; }
  else
    failed=$((failed + 1))
    echo "  failed: $text"
  fi
done

patterns=$("$MYPAL" patterns --all | field 'len(d)')
echo "Sentences: $sent, mistakes recorded: $recorded, queued: $queued, not flagged: $clean, failed: $failed"
echo "Patterns now: $patterns. Top 5 (all time):"
"$MYPAL" patterns --all | field '"\n".join("  %s  %s" % (p["count"], p["label"] or p["description"]) for p in d[:5])'
