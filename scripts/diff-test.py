#!/usr/bin/env python3
"""Differential test: the `mypal` CLI and the agent's HTTP API are two front ends over the same
core, so on the same data and the same input they must agree. Also checks that export -> import is
a no-op (round trip) and that both front ends reject the same bad input.

Needs the stack up, `make build`, `mypal init` done. Starts its own headless agent on :7422.
Writes a few test mistakes (apps "diff-*") and one goal, and deletes them again.

    scripts/diff-test.py            # exit 0 = every comparison agreed
"""
import json, os, subprocess, sys, time, urllib.error, urllib.request

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
HOME = os.environ.get("MYPAL_HOME") or os.path.expanduser("~/Library/Application Support/mypal")
CLI = os.path.join(ROOT, "target/debug/mypal")
PORT = 7422
passed = failed = 0


def cli(*args, stdin=None):
    p = subprocess.run([CLI, *args], capture_output=True, text=True, input=stdin)
    return p.returncode, (json.loads(p.stdout) if p.returncode == 0 else p.stderr)


def api(method, path, body=None):
    req = urllib.request.Request(f"http://127.0.0.1:{PORT}/api{path}", method=method,
                                 data=None if body is None else json.dumps(body).encode(),
                                 headers={"x-mypal-token": TOKEN, "content-type": "application/json"})
    try:
        with urllib.request.urlopen(req, timeout=300) as r:
            return r.status, json.loads(r.read())
    except urllib.error.HTTPError as e:
        return e.code, e.read().decode()


def same(name, a, b):
    global passed, failed
    if a == b:
        passed += 1
        print(f"PASS  {name}")
    else:
        failed += 1
        print(f"FAIL  {name}\n      cli: {json.dumps(a, ensure_ascii=False)[:400]}\n      api: {json.dumps(b, ensure_ascii=False)[:400]}")


def rows(export):
    """An export as {table: sorted rows}, independent of row order."""
    return {t: sorted(json.dumps(r, sort_keys=True) for r in v) for t, v in export.items() if isinstance(v, list)}


agent = subprocess.Popen([os.path.join(ROOT, "target/debug/mypal-agent")], stderr=subprocess.DEVNULL,
                         env={**os.environ, "MYPAL_HEADLESS": "1", "MYPAL_PORT": str(PORT)})
try:
    for _ in range(50):  # the agent writes the token on start
        try:
            TOKEN = open(os.path.join(HOME, "api-token")).read().strip()
            if api("GET", "/status")[0] == 200:
                break
        except OSError:
            pass
        time.sleep(0.2)

    print("== reads: same data through both front ends")
    st_c, st_a = cli("status")[1], api("GET", "/status")[1]
    same("status counts and mode", {k: st_c.get(k) for k in ("counts", "mode", "queued", "paused")},
         {k: st_a.get(k) for k in ("counts", "mode", "queued", "paused")})
    same("config", cli("config", "show")[1], api("GET", "/config")[1])
    same("mistakes", cli("mistakes", "--limit", "50")[1], api("GET", "/mistakes?limit=50")[1])
    same("patterns", cli("patterns")[1], api("GET", "/patterns")[1])
    same("patterns --all", cli("patterns", "--all")[1], api("GET", "/patterns?all=true")[1])
    same("patterns en 30d", cli("patterns", "--lang", "en", "--days", "30")[1], api("GET", "/patterns?lang=en&days=30")[1])
    same("goals", cli("goal", "list")[1], api("GET", "/goals")[1])
    for g in api("GET", "/goals")[1][:3]:
        same(f"progress {g['id'][:8]}", cli("goal", "progress", g["id"])[1], api("GET", f"/goals/{g['id']}/progress")[1])
    same("export", rows(cli("export")[1]), rows(api("GET", "/export")[1]))

    print("== check at temperature 0: same spans")
    for text in ["She go to school yesterday.", "He have two cat.", "Saya pergi kepasar karna lapar.",
                 "The results was good and we was happy.", "This sentence is correct."]:
        same(f"check {text!r}", cli("check", text)[1]["spans"], api("POST", "/check", {"text": text})[1])

    print("== sentence suggestion at temperature 0: same rewrite")
    for text in ["I am writing this message in order to let you know that I will not be able to attend the meeting tomorrow.",
                 "We shipped the new release to all customers yesterday."]:
        same(f"suggest {text[:40]!r}", cli("suggest", text)[1], api("POST", "/suggest", {"text": text})[1])

    print("== better words at temperature 0: same spans (F1-AC12)")
    for text in ["The new office is very big.", ""]:
        same(f"words {text!r}", cli("words", text)[1], api("POST", "/words", {"text": text})[1])
    same("words of empty text", {"words": []}, cli("words", "")[1])
    was = cli("config", "show")[1]["suggest_words"]
    same("suggest_words set by the api, seen by the cli", False, api("PUT", "/config", {"suggest_words": "false"})[0] == 200 and cli("config", "show")[1]["suggest_words"])
    same("suggest_words set by the cli, seen by the api", True, cli("config", "set", "suggest_words", "true")[0] == 0 and api("GET", "/config")[1]["suggest_words"])
    cli("config", "set", "suggest_words", json.dumps(was))

    print("== improve: same answer shape (wording varies by design)")
    c, a = cli("improve", "i think we should maybe meet tomorrow if you can")[1], api("POST", "/improve", {"text": "i think we should maybe meet tomorrow if you can"})[1]
    same("improve shape", sorted(c) if isinstance(c, dict) else type(c).__name__, sorted(a) if isinstance(a, dict) else type(a).__name__)

    print("== record: same mistake stored the same way")
    text = "She go to school yesterday."
    code, out = cli("check", text, "--record", "accepted", "--app", "diff-cli")
    spans = api("POST", "/check", {"text": text})[1]
    rec_c = (out.get("recorded") or [None])[0] if code == 0 else None
    rec_a = api("POST", "/record", {"span": spans[0], "app": "diff-api", "outcome": "accepted"})[1] if spans else None
    keys = ("original", "correction", "category", "lang", "sentence", "corrected_sentence", "pattern_id", "outcome")
    same("recorded mistake", rec_c and {k: rec_c[k] for k in keys}, rec_a and {k: rec_a[k] for k in keys})
    same("delete answers alike", cli("delete", "mistake", rec_c["id"])[1] if rec_c else None,
         api("POST", "/delete", {"kind": "mistake", "id": rec_a["id"]})[1] if rec_a else None)

    same("deleting it again deletes nothing", {"deleted": 0}, cli("delete", "mistake", rec_c["id"])[1] if rec_c else None)
    same("api agrees", {"deleted": 0}, api("POST", "/delete", {"kind": "mistake", "id": rec_a["id"]})[1] if rec_a else None)

    print("== offline queue: several senders at once store each mistake once")
    if spans:
        queue = os.path.join(HOME, "queue.jsonl")
        with open(queue, "a") as f:
            for i in range(4):
                f.write(json.dumps({"span": spans[0], "app": "diff-queue", "outcome": "accepted", "ts": 1700000000 + i}) + "\n")
        senders = [subprocess.Popen([CLI, "flush"], stdout=subprocess.DEVNULL) for _ in range(4)]
        for s in senders:
            s.wait()
        for _ in range(60):  # the running agent may be the sender: let it finish
            if cli("status")[1]["queued"] == 0:
                break
            time.sleep(1)
        stored = [m for m in api("GET", "/export")[1]["mistakes"] if m["app"] == "diff-queue"]
        same("each queued mistake stored once", [1700000000 + i for i in range(4)], sorted(m["ts"] for m in stored))
        for m in stored:
            cli("delete", "mistake", m["id"])

    print("== goals: add, then delete with its drills")
    goal = cli("goal", "add", "diff-test goal", "--lang", "en")[1]
    same("goal deleted", {"deleted": 1}, api("POST", "/delete", {"kind": "goal", "id": goal["id"]})[1])
    same("goal is gone", {"deleted": 0}, cli("delete", "goal", goal["id"])[1])
    left = api("GET", "/export")[1]
    same("nothing of it is left", [], [r for t in ("goals", "goal_patterns", "drills") for r in left[t] if goal["id"] in (r["id"], r.get("goal_id"))])

    print("== alternatives: same answer shape")
    alt = {"phrase": "makan", "translation": "Saya makan nasi.", "to": "id"}
    same("alternatives shape", sorted(cli("alternatives", "makan", "--in", alt["translation"], "--to", "id")[1]),
         sorted(api("POST", "/alternatives", alt)[1]))

    print("== export -> import round trip is a no-op")
    before = api("GET", "/export")[1]
    same("api import of own export inserts nothing", {"imported": 0}, api("POST", "/import", before)[1])
    path = os.path.join(HOME, "diff-export.json")
    json.dump(before, open(path, "w"))
    same("cli import of own export inserts nothing", {"imported": 0}, cli("import", path)[1])
    os.remove(path)
    same("export unchanged", rows(before), rows(api("GET", "/export")[1]))

    print("== bad input: both front ends refuse")
    for name, c_args, method, path, body in [
        ("translate to unknown language", ("translate", "hi", "--to", "xx"), "POST", "/translate", {"text": "hi", "to": "xx"}),
        ("translate bad formality", ("translate", "hi", "--to", "id", "--formality", "rude"), "POST", "/translate", {"text": "hi", "to": "id", "formality": "rude"}),
        ("improve bad tone", ("improve", "hi there", "--tone", "angry"), "POST", "/improve", {"text": "hi there", "tone": "angry"}),
        ("config unknown key", ("config", "set", "nope", "1"), "PUT", "/config", {"nope": "1"}),
        ("drills of unknown goal", ("goal", "drill", "no-such-goal"), "POST", "/goals/no-such-goal/drills", {}),
        ("progress of unknown goal", ("goal", "progress", "no-such-goal"), "GET", "/goals/no-such-goal/progress", None),
        ("answer of unknown drill", ("goal", "answer", "no-such-drill", "x"), "POST", "/drills/no-such-drill/answer", {"response": "x"}),
        ("import of a non-export", ("import", "/dev/null"), "POST", "/import", {"x": 1}),
        ("master an unknown pattern", ("master", "no-such-pattern"), "POST", "/patterns/no-such-pattern/master", {"on": True}),
        ("suppress an unknown pattern", ("suppress", "no-such-pattern"), "POST", "/patterns/no-such-pattern/suppress", {"on": True}),
        ("record an unknown outcome", ("check", "She go home.", "--record", "bogus"), "POST", "/record",
         {"span": spans[0] if spans else None, "app": "diff-api", "outcome": "bogus"}),
        ("config bad value", ("config", "set", "debounce_ms", "fast"), "PUT", "/config", {"debounce_ms": "fast"}),
        ("config bad suggest_words", ("config", "set", "suggest_words", "maybe"), "PUT", "/config", {"suggest_words": "maybe"}),
        ("alternatives for a phrase not in the translation", ("alternatives", "pizza", "--in", "Saya makan nasi.", "--to", "id"),
         "POST", "/alternatives", {"phrase": "pizza", "translation": "Saya makan nasi.", "to": "id"}),
    ]:
        # Bad input is the caller's mistake: the API answers 400, never 500.
        same(f"refuses: {name}", (True, 400), (cli(*c_args)[0] != 0, api(method, path, body)[0]))
finally:
    agent.terminate()

print(f"\n{passed} passed, {failed} failed")
sys.exit(1 if failed else 0)
