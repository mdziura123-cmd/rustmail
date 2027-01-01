"""Mały serwer SMTP do testów (tylko biblioteka standardowa). Użycie: smtp.py CERT KLUCZ
465 = TLS od razu, 587 = STARTTLS. Przyjmuje pocztę dopiero po szyfrowaniu i zalogowaniu, odrzuca ujawnione Bcc."""
import base64
import socketserver
import ssl
import sys
import threading

USERS = {"jan@rmtest.pl": "tajne", "janek": "żółć 1"}
CTX = ssl.create_default_context(ssl.Purpose.CLIENT_AUTH)
CTX.load_cert_chain(sys.argv[1], sys.argv[2])


class Session(socketserver.BaseRequestHandler):
    def say(self, text):
        self.f.write(text.encode() + b"\r\n")
        self.f.flush()

    def secure(self):
        self.sock = CTX.wrap_socket(self.sock, server_side=True)
        self.f = self.sock.makefile("rwb")
        self.tls, self.user = True, None

    def handle(self):
        try:
            self.talk()
        except OSError:
            pass  # test wykrywania serwerów rozłącza się w połowie rozmowy

    def talk(self):
        self.sock, self.tls, self.user = self.request, False, None
        self.sock.settimeout(30)
        self.f = self.sock.makefile("rwb")
        if self.server.server_address[1] == 465:
            self.secure()
        self.say("220 test")
        rcpt = []
        while line := self.f.readline():
            cmd, _, arg = line.decode().strip().partition(" ")
            cmd = cmd.upper()
            if cmd == "EHLO":
                self.say("250-test\r\n250 AUTH PLAIN" if self.tls else "250-test\r\n250 STARTTLS")
            elif cmd == "STARTTLS" and not self.tls:
                self.say("220 ok")
                self.secure()
            elif cmd == "QUIT":
                return self.say("221 pa")
            elif not self.tls:
                self.say("530 najpierw STARTTLS")
            elif cmd == "AUTH":
                _, user, password = base64.b64decode(arg.split()[1]).decode().split("\0")
                self.user = user if USERS.get(user) == password else None
                self.say("235 ok" if self.user else "535 zle haslo")
            elif not self.user:
                self.say("530 najpierw logowanie")
            elif cmd in ("MAIL", "RCPT"):
                rcpt = rcpt + [arg] if cmd == "RCPT" else []
                self.say("250 ok")
            elif cmd == "DATA":
                self.say("354 dawaj")
                data = []
                while (row := self.f.readline()) not in (b".\r\n", b""):
                    data.append(row[1:] if row.startswith(b".") else row)
                head, _, body = b"".join(data).partition(b"\r\n\r\n")
                bad = b"\nbcc:" in head.lower() or not rcpt or (b"kropka" in body and not body.startswith(b".kropka"))
                self.say("554 zla wiadomosc" if bad else "250 ok")
            else:
                self.say("502 nie znam")


class Server(socketserver.ThreadingTCPServer):
    allow_reuse_address = daemon_threads = True


threading.Thread(target=Server(("127.0.0.1", 587), Session).serve_forever, daemon=True).start()
Server(("127.0.0.1", 465), Session).serve_forever()
