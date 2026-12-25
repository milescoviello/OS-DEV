#!/usr/bin/env python3
import http.server
import ssl
import sys

PAGE = b"<title>served</title><div style='background:#00c800;height:400px'>served over TLS</div>"


class Page(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        self.send_response(200)
        self.send_header("Content-Type", "text/html")
        self.send_header("Content-Length", str(len(PAGE)))
        self.end_headers()
        self.wfile.write(PAGE)


class Server(http.server.HTTPServer):
    def get_request(self):
        try:
            return super().get_request()
        except OSError:
            print("refused by the client", file=sys.stderr, flush=True)
            raise


context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
context.load_cert_chain(sys.argv[1])
server = Server(("127.0.0.1", 0), Page)
server.socket = context.wrap_socket(server.socket, server_side=True)
print(server.server_port, flush=True)
server.serve_forever()
