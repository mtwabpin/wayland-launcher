"""A mouse for the tests, only for a throwaway compositor (tools/nested). One device that stays, unlike `wlrctl`, which plugs one in and out for
each move. Reads lines and answers each with "done" when the compositor has seen it:
  hand X Y    goes there in steps, rests 100 ms and clicks, as a hand does
  jump X Y    from a corner straight there, and clicks at once
  move X Y    goes there in steps"""
import os, socket, struct, sys, time

LEFT = 0x110
run = os.environ["XDG_RUNTIME_DIR"]
if "/nested." not in run:
    sys.exit("only inside tools/nested")
wire = socket.socket(socket.AF_UNIX)
wire.connect(os.path.join(run, os.environ["WAYLAND_DISPLAY"]))
DISPLAY, REGISTRY, MANAGER, POINTER = 1, 2, 4, 5  # 3 is the first round trip: numbers must not have gaps.
last, waiting = REGISTRY, b""


def text(value):
    data = value.encode() + b"\0"
    return struct.pack("<I", len(data)) + data + bytes(-len(data) % 4)


def send(target, request, data=b""):
    wire.sendall(struct.pack("<II", target, (8 + len(data)) << 16 | request) + data)


def round_trip():
    """Everything the compositor has to say until it has seen what we sent."""
    global last, waiting
    last += 1
    send(DISPLAY, 0, struct.pack("<I", last))
    while True:
        while len(waiting) < 8 or len(waiting) < struct.unpack_from("<I", waiting, 4)[0] >> 16:
            more = wire.recv(65536)
            if not more:
                sys.exit("the compositor is gone")
            waiting += more
        target, head = struct.unpack_from("<II", waiting)
        event, data, waiting = head & 0xFFFF, waiting[8 : head >> 16], waiting[head >> 16 :]
        if target == DISPLAY and event == 0:
            sys.exit(f"the compositor says: {data[12:]!r}")
        if target == last:
            return
        yield target, event, data


def tell(request, *numbers):
    send(POINTER, request, struct.pack(f"<{len(numbers)}i", *numbers))
    if request != 4:
        send(POINTER, 4)  # frame


def now():
    return int(time.monotonic() * 1000) & 0x7FFFFFFF


def by(dx, dy):
    tell(0, now(), round(dx * 256), round(dy * 256))


def click(held):
    tell(2, now(), LEFT, 1)
    time.sleep(held)
    tell(2, now(), LEFT, 0)


send(DISPLAY, 1, struct.pack("<I", REGISTRY))
known = {}
for target, event, data in round_trip():
    if target == REGISTRY and event == 0:
        name, size = struct.unpack_from("<II", data)
        known[data[8 : 7 + size].decode()] = name
manager = "zwlr_virtual_pointer_manager_v1"
send(REGISTRY, 0, struct.pack("<I", known[manager]) + text(manager) + struct.pack("<II", 1, MANAGER))
send(MANAGER, 0, struct.pack("<II", 0, POINTER))
last = POINTER
by(-9999, -9999)
at = (0, 0)
list(round_trip())
print("ready", flush=True)
for line in sys.stdin:
    how, x, y = line.split()
    x, y = float(x), float(y)
    if how == "jump":
        by(-9999, -9999)
        by(x, y)
        click(0)
    else:
        steps = 12
        for step in range(steps):
            by((x - at[0]) / steps, (y - at[1]) / steps)
            time.sleep(0.008)
        if how == "hand":
            time.sleep(0.1)
            click(0.06)
    at = (x, y)
    list(round_trip())
    print("done", flush=True)
