"""Pretends to be the desktop's program for file dialogs (org.freedesktop.portal.FileChooser) on the bus of the test: dialog.sh.
It speaks the few messages of D-Bus that this needs, so that Python alone is enough. It notes what it is asked on its output, and answers as the
file `mode` says: with a path, "cancel", "never", or "late", which waits for the file `now`."""
import os, socket, struct, sys, time

CALL, RETURN, ERROR, SIGNAL = 1, 2, 3, 4
PATH, INTERFACE, MEMBER, ERROR_NAME, REPLY_TO, TO, FROM, SIGNATURE = 1, 2, 3, 4, 5, 6, 7, 8
KINDS = {PATH: "o", REPLY_TO: "u", SIGNATURE: "g"}  # The rest is text.


def pad(data, n):
    return data + bytes(-len(data) % n)


def number(data, value):
    return pad(data, 4) + struct.pack("<I", value)


def text(data, value):
    return number(data, len(value.encode())) + value.encode() + b"\0"


def kind(data, value):
    return data + bytes([len(value)]) + value.encode() + b"\0"


def read_text(data, at):
    at += -at % 4
    n = struct.unpack_from("<I", data, at)[0]
    return data[at + 4 : at + 4 + n].decode(), at + 5 + n


class Bus:
    def __init__(self):
        self.socket = socket.socket(socket.AF_UNIX)
        self.socket.connect(os.environ["DBUS_SESSION_BUS_ADDRESS"].removeprefix("unix:path="))
        self.socket.sendall(b"\0AUTH EXTERNAL " + str(os.getuid()).encode().hex().encode() + b"\r\n")
        assert self.socket.recv(200).startswith(b"OK")
        self.socket.sendall(b"BEGIN\r\n")
        self.serial = 0
        bus = {PATH: "/org/freedesktop/DBus", INTERFACE: "org.freedesktop.DBus", TO: "org.freedesktop.DBus"}
        self.send(CALL, bus | {MEMBER: "Hello"})
        self.send(CALL, bus | {MEMBER: "RequestName", SIGNATURE: "su"}, number(text(b"", "org.freedesktop.portal.Desktop"), 0))

    def send(self, what, fields, body=b""):
        self.serial += 1
        head = b""
        for code, value in fields.items():
            sign = KINDS.get(code, "s")
            head = kind(pad(head, 8) + bytes([code]), sign)
            head = number(head, value) if sign == "u" else kind(head, value) if sign == "g" else text(head, value)
        self.socket.sendall(pad(struct.pack("<cBBBIII", b"l", what, 0, 1, len(body), self.serial, len(head)) + head, 8) + body)

    def exactly(self, n):
        data = b""
        while len(data) < n:
            more = self.socket.recv(n - len(data))
            if not more:
                sys.exit()
            data += more
        return data

    def receive(self):
        order, what, _, _, size, serial, n = struct.unpack("<cBBBIII", self.exactly(16))
        assert order == b"l"
        head, at, fields = self.exactly(n + -n % 8), 0, {"serial": serial}
        while at < n:
            at += -at % 8
            code, sign = head[at], chr(head[at + 2])
            at += 4
            if sign == "u":
                at += -at % 4
                fields[code], at = struct.unpack_from("<I", head, at)[0], at + 4
            elif sign == "g":
                fields[code], at = head[at + 1 : at + 1 + head[at]].decode(), at + head[at] + 2
            else:
                fields[code], at = read_text(head, at)
        return what, fields, self.exactly(size)


def answer(mode):
    """The body of a Response: how it went, and the files as `uris`."""
    if mode == "cancel":
        return pad(number(number(b"", 1), 0), 8)
    files = text(b"", "file://" + mode.replace(" ", "%20"))
    entry = kind(text(b"", "uris"), "as")
    entry = number(entry, len(files)) + files
    return pad(number(number(b"", 0), len(entry)), 8) + entry


bus = Bus()
print("ready", flush=True)
while True:
    what, fields, body = bus.receive()
    if what != CALL:
        continue
    back = {REPLY_TO: fields["serial"], TO: fields[FROM]}
    member = fields[MEMBER]
    if member == "Get":
        bus.send(RETURN, back | {SIGNATURE: "v"}, number(kind(b"", "u"), 4))
    elif member == "GetAll":
        entry = number(kind(text(b"", "version"), "u"), 4)
        bus.send(RETURN, back | {SIGNATURE: "a{sv}"}, pad(number(b"", len(entry)), 8) + entry)
    elif member == "OpenFile":
        parent, at = read_text(body, 0)
        title, _ = read_text(body, at)
        token, _ = read_text(body, body.index(b"handle_token\0") + 16)
        with open("mode") as file:
            mode = file.read().strip()
        print(f"asked for {title!r} with the parent {parent!r}", flush=True)
        handle = f"/org/freedesktop/portal/desktop/request/{fields[FROM][1:].replace('.', '_')}/{token}"
        bus.send(RETURN, back | {SIGNATURE: "o"}, text(b"", handle))
        if mode == "never":
            continue
        if mode == "late":
            while not os.path.exists("now"):
                time.sleep(0.05)
            mode = "/tmp/late.png"
        else:
            time.sleep(1.5)
        response = {PATH: handle, INTERFACE: "org.freedesktop.portal.Request", MEMBER: "Response", SIGNATURE: "ua{sv}"}
        bus.send(SIGNAL, response, answer(mode))
        print("answered", flush=True)
    else:
        bus.send(ERROR, back | {ERROR_NAME: "org.freedesktop.DBus.Error.UnknownMethod"})
