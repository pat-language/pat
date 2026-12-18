"""A STARTTLS test server (SMTP's shape): it greets in clear, waits for
STARTTLS, says go ahead, switches the socket to TLS and echoes one line
in upper case. It serves `count` connections, then exits; its port is
the first line it prints."""
import socket, ssl, sys

count = int(sys.argv[1])
ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
ctx.load_cert_chain("server.pem", "server.key")
s = socket.socket()
s.bind(("127.0.0.1", 0))
s.listen(4)
s.settimeout(30)
print(s.getsockname()[1], flush=True)
for _ in range(count):
    c, _ = s.accept()
    c.settimeout(10)
    try:
        c.sendall(b"220 ready\r\n")
        line = b""
        while not line.endswith(b"\r\n"):
            line += c.recv(1)
        if line != b"STARTTLS\r\n":
            c.close()
            continue
        c.sendall(b"220 go ahead\r\n")
        t = ctx.wrap_socket(c, server_side=True)
        data = b""
        while not data.endswith(b"\n"):
            more = t.recv(100)
            if not more:
                break
            data += more
        t.sendall(data.upper())
        t.close()
    except (ssl.SSLError, OSError):
        c.close()
