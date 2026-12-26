"""A made-up list of plugins in two versions, and a web server on this computer with their files: for catalogue.sh.
  catalogue.py <folder>    writes list-1.json and list-2.json there, then the address of the server into `web`, and what it is asked into `asked`"""
import hashlib, json, os, sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

folder = sys.argv[1]
served = {}


def head(title, version, more=""):
    return f"-- @title {title}\n-- @desc Made up for a test\n-- @version {version}\n-- @command\n{more}"


tide = 'local high = "six"\nlog("high at " .. high)\n'
# The new one wants to ask a website, and has letters that turn the direction of the text, which the page has to show.
turned = '-- harmless \u202e)(live\u202c\n'
net = "-- @uses internet\n-- @connects example.org\n"
# Lines that are far too long, of letters that are wide or look empty: their end has to be there in the picture, and not far to the right.
wide = "".join(f"-- {sign * 140} the end\n" for sign in "W長\u102a\ufdfd\u3000")
rows = wide + "".join(f"-- {n}: the road from here to there and back, for the atlas of row {n % 97}\n" for n in range(9000))
versions = [
    {"planted-tide": head("Planted tide", "1.0") + tide, "planted-atlas": head("Planted atlas", "1.0") + 'log("one map")\n'},
    {"planted-tide": head("Planted tide", "2.0", net) + turned + tide.replace("six", "seven"),
     "planted-atlas": head("Planted atlas", "2.0") + rows + 'log("many maps")\n'},
]
for n, plugins in enumerate(versions, 1):
    commit, entries = str(n) * 40, []
    for name, text in plugins.items():
        data = text.encode()
        served[f"/ann/things/{commit}/scripts/{name}/{name}.lua"] = data
        file = {"path": f"{name}.lua", "size": len(data), "sha256": hashlib.sha256(data).hexdigest()}
        entries.append({"name": name, "title": name.replace("-", " ").capitalize(), "about": "Made up for a test", "author": "Ann Planted",
                        "version": f"{n}.0", "tags": ["planted"], "here": "runs", "files": [file]})
    with open(os.path.join(folder, f"list-{n}.json"), "w") as f:
        json.dump({"repository": "ann/things", "commit": commit, "date": n, "licence": "MIT", "notice": "Ann's licence", "plugins": entries}, f)


class Files(BaseHTTPRequestHandler):
    def do_GET(self):
        data = served.get(self.path)
        with open(os.path.join(folder, "asked"), "a") as f:
            f.write(f"{self.path}\n")
        self.send_response(200 if data else 404)
        self.send_header("Content-Length", str(len(data or b"")))
        self.end_headers()
        self.wfile.write(data or b"")

    def log_message(self, *_):
        pass


server = ThreadingHTTPServer(("127.0.0.1", 0), Files)
with open(os.path.join(folder, "web.new"), "w") as f:
    f.write(f"127.0.0.1:{server.server_port}")
os.rename(os.path.join(folder, "web.new"), os.path.join(folder, "web"))
server.serve_forever()
