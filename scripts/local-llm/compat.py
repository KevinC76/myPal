#!/usr/bin/env python3
"""OpenAI-compat shim between Meridian 3.0.0 and llama.cpp's llama-server.

Meridian sends `null` for unused message fields (name, tool_calls, ...), which llama-server
rejects, and requires `usage.completion_tokens` on embedding responses, which llama-server
omits. This proxy fixes both and passes everything else through unchanged.

    python3 compat.py [listen_port] [upstream]   # default 8081 -> http://127.0.0.1:8090
"""
import http.server, json, sys, urllib.request, urllib.error

PORT = int(sys.argv[1]) if len(sys.argv) > 1 else 8081
UP = sys.argv[2] if len(sys.argv) > 2 else "http://127.0.0.1:8090"


def drop_nulls(x):
    if isinstance(x, dict):
        return {k: drop_nulls(v) for k, v in x.items() if v is not None}
    if isinstance(x, list):
        return [drop_nulls(v) for v in x]
    return x


class H(http.server.BaseHTTPRequestHandler):
    def _forward(self, body=None):
        if body is not None and self.headers.get("content-type", "").startswith("application/json"):
            body = json.dumps(drop_nulls(json.loads(body or b"{}"))).encode()
        req = urllib.request.Request(UP + self.path, data=body, method=self.command,
                                     headers={"content-type": "application/json"})
        try:
            with urllib.request.urlopen(req, timeout=300) as r:
                status, data = r.status, r.read()
        except urllib.error.HTTPError as e:
            status, data = e.code, e.read()
        if self.path.startswith("/v1/embeddings") and status == 200:
            d = json.loads(data)
            d.setdefault("usage", {}).setdefault("completion_tokens", 0)
            data = json.dumps(d).encode()
        self.send_response(status)
        self.send_header("content-type", "application/json")
        self.send_header("content-length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def do_GET(self):
        self._forward()

    def do_POST(self):
        self._forward(self.rfile.read(int(self.headers.get("content-length", 0))))

    def log_message(self, *a):
        pass


if __name__ == "__main__":
    # Docker Desktop reaches host loopback via host.docker.internal, so loopback is enough.
    http.server.ThreadingHTTPServer(("127.0.0.1", PORT), H).serve_forever()
