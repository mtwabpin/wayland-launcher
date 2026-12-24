#!/usr/bin/env python3
"""Write the shaders in docs/mockup/shaders.js to shaders/*.frag, byte for byte, plus their licence.

    ./extract.py            write the files
    ./extract.py --check    fail if the files differ from the mockup
"""
import pathlib, re, sys

here = pathlib.Path(__file__).resolve().parent
js = (here / "../../docs/mockup/shaders.js").read_text()
licence = re.match(r"/\*(.*?)\*/", js, re.S)[1].strip() + "\n"
shaders = re.findall(r'^"([\w-]+)": `(.*?)`,?$', js, re.S | re.M)
# A template literal would need unescaping if it held any of these.
assert shaders and not any("\\" in s or "${" in s for _, s in shaders)
want = {"LICENSE": licence} | {f"{name}.frag": src + "\n" for name, src in shaders}

out = here / "shaders"
if "--check" in sys.argv:
    bad = [n for n, text in want.items() if not (out / n).exists() or (out / n).read_text() != text]
    sys.exit(f"differs from the mockup: {bad}" if bad else print(f"{len(shaders)} shaders match") or 0)
out.mkdir(exist_ok=True)
for name, text in want.items():
    (out / name).write_text(text)
print(f"wrote {len(shaders)} shaders:", *(n for n, _ in shaders))
