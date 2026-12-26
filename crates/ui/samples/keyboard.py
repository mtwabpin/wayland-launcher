"""A keyboard for the tests, only for a throwaway compositor (tools/nested). It has a real layout, unlike `wtype`, which makes up one of its own in which
every sign has a key: here a sign may need a dead key, or another key held down.
  keyboard.py LAYOUT[:VARIANT[:OPTIONS]] what...     one after the other:
    AD01      presses the key with this name in xkb (`xkbcli interactive-wayland` shows them) and lets it go
    +AD01     presses it, -AD01 lets it go
    ~AD01     does what an input method does with a key that is held down: lets it go and presses it, at the same time
    =LAYOUT…  another layout from here on
    300       waits so many milliseconds
All keys that are still down go up at the end, and the keyboard is unplugged."""
import ctypes, os, socket, struct, sys, time

xkb = ctypes.CDLL("libxkbcommon.so.0")
for name in "xkb_context_new", "xkb_keymap_new_from_names", "xkb_keymap_get_as_string", "xkb_state_new":
    getattr(xkb, name).restype = ctypes.c_void_p
run = os.environ["XDG_RUNTIME_DIR"]
if "/nested." not in run:
    sys.exit("only inside tools/nested")
wire = socket.socket(socket.AF_UNIX)
wire.connect(os.path.join(run, os.environ["WAYLAND_DISPLAY"]))
DISPLAY, REGISTRY, SEAT, MANAGER, KEYBOARD = 1, 2, 4, 5, 6  # 3 is the first round trip: numbers must not have gaps.
last, waiting = REGISTRY, b""


def text(value):
    data = value.encode() + b"\0"
    return struct.pack("<I", len(data)) + data + bytes(-len(data) % 4)


def send(target, request, data=b"", file=None):
    message = struct.pack("<II", target, (8 + len(data)) << 16 | request) + data
    if file is None:
        wire.sendall(message)
    else:
        socket.send_fds(wire, [message], [file])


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


def clock():
    return int(time.monotonic() * 1000) & 0x7FFFFFFF


class Names(ctypes.Structure):
    _fields_ = [(n, ctypes.c_char_p) for n in ("rules", "model", "layout", "variant", "options")]


def layout(which):
    """Tells the compositor what the keys mean from now on."""
    global keymap, state
    parts = [p.encode() for p in which.split(":", 2)] + [b"", b""]
    names = Names(b"evdev", b"pc105", *parts[:3])
    keymap = ctypes.c_void_p(xkb.xkb_keymap_new_from_names(context, ctypes.byref(names), 0))
    if not keymap.value:
        sys.exit(f"there is no layout {which}")
    state = ctypes.c_void_p(xkb.xkb_state_new(keymap))
    words = ctypes.string_at(ctypes.c_void_p(xkb.xkb_keymap_get_as_string(keymap, 1))) + b"\0"
    file = os.memfd_create("keymap")
    os.write(file, words)
    send(KEYBOARD, 0, struct.pack("<II", 1, len(words)), file)
    os.close(file)


def key(name, down, now=None):
    code = xkb.xkb_keymap_key_by_name(keymap, name.encode())
    if code == 0xFFFFFFFF or code == -1:
        sys.exit(f"there is no key {name}")
    held.add(name) if down else held.discard(name)
    send(KEYBOARD, 1, struct.pack("<III", now or clock(), code - 8, down))
    # As the compositor does it for a real keyboard: which modifiers are on now.
    xkb.xkb_state_update_key(state, code, down)
    send(KEYBOARD, 2, struct.pack("<IIII", *(xkb.xkb_state_serialize_mods(state, part) for part in (1, 2, 4)), xkb.xkb_state_serialize_layout(state, 128)))
    list(round_trip())


context, held = ctypes.c_void_p(xkb.xkb_context_new(0)), set()
send(DISPLAY, 1, struct.pack("<I", REGISTRY))
known = {}
for target, event, data in round_trip():
    if target == REGISTRY and event == 0:
        name, size = struct.unpack_from("<II", data)
        known[data[8 : 7 + size].decode()] = name
manager = "zwp_virtual_keyboard_manager_v1"
send(REGISTRY, 0, struct.pack("<I", known["wl_seat"]) + text("wl_seat") + struct.pack("<II", 1, SEAT))
send(REGISTRY, 0, struct.pack("<I", known[manager]) + text(manager) + struct.pack("<II", 1, MANAGER))
send(MANAGER, 0, struct.pack("<II", SEAT, KEYBOARD))
last = KEYBOARD
layout(sys.argv[1])
list(round_trip())
time.sleep(0.05)
for what in sys.argv[2:]:
    if what[0] == "=":
        layout(what[1:])
        list(round_trip())
    elif what.isdigit():
        time.sleep(int(what) / 1000)
    elif what[0] == "~":
        now = clock()
        key(what[1:], False, now)
        key(what[1:], True, now)
    elif what[0] in "+-":
        key(what[1:], what[0] == "+")
    else:
        key(what, True)
        time.sleep(0.01)
        key(what, False)
for name in sorted(held):
    key(name, False)
time.sleep(0.05)
