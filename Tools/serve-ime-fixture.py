"""Serve constant IME test markup on loopback, without filesystem access."""
from http.server import BaseHTTPRequestHandler, HTTPServer
import argparse
from pathlib import Path
import json

def position_html():
    cases = json.loads(Path(__file__).with_name('candidate-position-cases.json').read_text())
    return Path(__file__).with_name('candidate-position.html').read_text().replace('/*POSITION_CASES*/ {}', json.dumps(cases, ensure_ascii=False)).encode()

HTML = """<!doctype html><html lang="ja"><meta charset="utf-8">
<title>OreoreIME 検証専用</title>
<style>body{font:18px system-ui;max-width:720px;margin:60px auto;padding:24px}
textarea{box-sizing:border-box;width:100%;height:220px;font:28px system-ui;padding:16px}
button{font:inherit;margin-top:16px}</style>
<h1>OreoreIME 検証専用</h1><p>soshiki → Space → Enter</p>
<form><textarea aria-label="IME検証欄" autocomplete="off" spellcheck="false"></textarea>
<button type="reset">検証欄をクリア</button></form></html>""".encode()


class Fixture(BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path not in ["/ime-probe", "/candidate-position"]:
            self.send_error(404)
            return
        position = self.path == "/candidate-position"
        body = position_html() if position else HTML
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Security-Policy", "default-src 'none'; style-src 'unsafe-inline'; " + ("script-src 'unsafe-inline'; frame-src 'self' about:; " if position else "") + "form-action 'none'; frame-ancestors 'none'")
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *_):
        pass


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--port", type=int, default=18761)
    args = parser.parse_args()
    server = HTTPServer(("127.0.0.1", args.port), Fixture)
    print(f"http://127.0.0.1:{args.port}/ime-probe", flush=True)
    server.serve_forever()
