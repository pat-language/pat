"""An HTTP server for std.http's downloads to a file: /big/N sends N
bytes framed by Content-Length, /chunked/N the same in chunks, /redir
answers 302 to /big/1000, anything else 404 "no". The bytes are
i % 251 for i in 0..N, made as they are sent. It serves until killed;
its port is the first line it prints."""
import http.server, sys

PATTERN = bytes(i % 251 for i in range(251 * 256))


def produce(n):
    off = 0
    while off < n:
        k = min(len(PATTERN) - off % 251, n - off)
        start = off % 251
        yield PATTERN[start:start + k]
        off += k


class H(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *a):
        pass

    def do_GET(self):
        parts = self.path.strip("/").split("/")
        if parts[0] == "big":
            n = int(parts[1])
            self.send_response(200)
            self.send_header("Content-Length", str(n))
            self.end_headers()
            for b in produce(n):
                self.wfile.write(b)
        elif parts[0] == "chunked":
            n = int(parts[1])
            self.send_response(200)
            self.send_header("Transfer-Encoding", "chunked")
            self.end_headers()
            for b in produce(n):
                self.wfile.write(b"%x\r\n" % len(b) + b + b"\r\n")
            self.wfile.write(b"0\r\n\r\n")
        elif parts[0] == "redir":
            self.send_response(302)
            self.send_header("Location", "/big/1000")
            self.send_header("Content-Length", "5")
            self.end_headers()
            self.wfile.write(b"moved")
        else:
            self.send_response(404)
            self.send_header("Content-Length", "2")
            self.end_headers()
            self.wfile.write(b"no")
        self.close_connection = True


s = http.server.ThreadingHTTPServer(("127.0.0.1", 0), H)
print(s.server_address[1], flush=True)
s.serve_forever()
