#!/usr/bin/env python3
"""Two start-up and shutdown rules of the agent:
 - it does not answer the API before the tables exist (the "table mistakes does not exist" error);
 - SIGTERM stops the ChironDB it started (none is left listening).

    scripts/startup-race.py [AGENT_BINARY] [TRIALS]      (default: target/debug/mypal-agent, 10)

Starts the agent on an empty store (own home, API on 7430, ChironDB on 7450) and sends the first
request the moment the API accepts connections. Needs a `chirondb` binary next to the agent.
"""
import os, shutil, signal, socket, subprocess, sys, tempfile, time

agent = sys.argv[1] if len(sys.argv) > 1 else "target/debug/mypal-agent"
trials = int(sys.argv[2]) if len(sys.argv) > 2 else 10
API, DB = 7430, 7450


def get(token, path):
    s = socket.create_connection(("127.0.0.1", API), 1)
    s.sendall(f"GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{API}\r\nx-mypal-token: {token}\r\nConnection: close\r\n\r\n".encode())
    out = b""
    while chunk := s.recv(65536):
        out += chunk
    return out.decode(errors="replace")


def free_db():
    subprocess.run(f"for p in $(lsof -nP -iTCP:{DB} -sTCP:LISTEN -t); do kill -TERM $p; done", shell=True)
    time.sleep(0.7)


free_db()  # a ChironDB still shutting down from an earlier run would be reused, not started
bad = 0
for t in range(trials):
    home = tempfile.mkdtemp(prefix="mypal-race-")
    with open(f"{home}/config.json", "w") as f:
        f.write(f'{{"chirondb_url": "http://127.0.0.1:{DB}"}}')
    env = dict(os.environ, MYPAL_HOME=home, MYPAL_PORT=str(API), MYPAL_HEADLESS="1")
    p = subprocess.Popen([agent], env=env, stderr=subprocess.DEVNULL)
    token_file = f"{home}/api-token"
    while not (os.path.exists(token_file) and os.path.getsize(token_file)):
        time.sleep(0.001)
    token = open(token_file).read().strip()
    first = None
    while first is None:
        try:
            first = get(token, "/api/patterns")
        except OSError:
            time.sleep(0.0005)
    if " 200" not in first.split("\r\n")[0]:
        bad += 1
        print(f"trial {t}: first request failed: {first.split(chr(13) + chr(10) + chr(13) + chr(10), 1)[-1][:140]}")
    p.send_signal(signal.SIGTERM)
    p.wait()
    time.sleep(1.5)  # ChironDB shuts down cleanly after the agent has gone
    if subprocess.run(f"lsof -nP -iTCP:{DB} -sTCP:LISTEN -t", shell=True, capture_output=True).stdout.strip():
        bad += 1
        print(f"trial {t}: ChironDB still running after SIGTERM")
    free_db()
    shutil.rmtree(home, ignore_errors=True)
print(f"{trials} trials, {bad} failures")
sys.exit(1 if bad else 0)
