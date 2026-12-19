"""Protocol smoke test: drive the zed-color-lsp binary over stdio.

Usage: python server/tests/smoke.py [path-to-binary] [file.py]
"""
import json
import pathlib
import subprocess
import sys

root = pathlib.Path(__file__).resolve().parents[2]
binary = sys.argv[1] if len(sys.argv) > 1 else "zed-color-lsp"
sample = pathlib.Path(sys.argv[2]) if len(sys.argv) > 2 else root / "examples" / "colors.py"
text = sample.read_text(encoding="utf-8")
uri = sample.as_uri()

import os

# The picker answers this color instead of opening the Windows dialog.
env = dict(os.environ, ZED_COLOR_LSP_FAKE_PICK="0,255,128")
proc = subprocess.Popen([binary], stdin=subprocess.PIPE, stdout=subprocess.PIPE, env=env)
_id = 0


def send(method, params, notify=False):
    global _id
    msg = {"jsonrpc": "2.0", "method": method, "params": params}
    if not notify:
        _id += 1
        msg["id"] = _id
    body = json.dumps(msg).encode()
    proc.stdin.write(b"Content-Length: %d\r\n\r\n" % len(body) + body)
    proc.stdin.flush()
    if notify:
        return None
    resp = read()
    assert "error" not in resp, resp
    return resp["result"]


def write(msg):
    body = json.dumps(msg).encode()
    proc.stdin.write(b"Content-Length: %d\r\n\r\n" % len(body) + body)
    proc.stdin.flush()


def read():
    headers = {}
    while True:
        line = proc.stdout.readline().strip()
        if not line:
            break
        k, v = line.decode().split(":", 1)
        headers[k.lower()] = v.strip()
    return json.loads(proc.stdout.read(int(headers["content-length"])))


init = send("initialize", {"processId": None, "rootUri": None, "capabilities": {}})
assert init["capabilities"]["colorProvider"], init
# The color dialog exists on Windows only; elsewhere the server leaves it out.
HAS_PICKER = "executeCommandProvider" in init["capabilities"]
print("picker:", "yes" if HAS_PICKER else "no (not Windows)")
send("initialized", {}, notify=True)
send("textDocument/didOpen", {"textDocument": {"uri": uri, "languageId": "python", "version": 1, "text": text}}, notify=True)

lines = text.splitlines()


def snippet(r):
    s, e = r["start"], r["end"]
    return lines[s["line"]][s["character"]:e["character"]]


colors = send("textDocument/documentColor", {"textDocument": {"uri": uri}})
print(f"{len(colors)} colors:")
for c in colors:
    col = c["color"]
    print(f"  L{c['range']['start']['line'] + 1:<3} {snippet(c['range']):<28} "
          f"rgba=({col['red']:.3f}, {col['green']:.3f}, {col['blue']:.3f}, {col['alpha']:.3f})")

first = colors[0]
pres = send("textDocument/colorPresentation",
            {"textDocument": {"uri": uri}, "color": first["color"], "range": first["range"]})
print("\ncolorPresentation for", snippet(first["range"]), "->", [p["label"] for p in pres])

for c in colors[:1] + colors[-1:]:
    acts = send("textDocument/codeAction", {
        "textDocument": {"uri": uri},
        "range": {"start": c["range"]["start"], "end": c["range"]["start"]},
        "context": {"diagnostics": []},
    })
    print(f"\ncodeActions at {snippet(c['range'])}:")
    for a in acts:
        if "edit" not in a:
            print(f"  {a['title']:<45} runs {a['command']['command']}")
            continue
        edit = a["edit"]["changes"][uri][0]
        print(f"  {a['title']:<45} replaces {snippet(edit['range'])!r}")

# Pick color: run the action's command, then expect the server's applyEdit.
for c in colors if HAS_PICKER else []:
    acts = send("textDocument/codeAction", {
        "textDocument": {"uri": uri},
        "range": {"start": c["range"]["start"], "end": c["range"]["start"]},
        "context": {"diagnostics": []},
    })
    pick = next(a for a in acts if a.get("command"))
    assert acts[0] is pick and pick["title"].startswith("Pick color"), acts
    assert send("workspace/executeCommand", pick["command"]) is None
    req = read()
    assert req["method"] == "workspace/applyEdit", req
    edit = req["params"]["edit"]["changes"][uri][0]
    write({"jsonrpc": "2.0", "id": req["id"], "result": {"applied": True}})
    print(f"  pick at {snippet(c['range']):<28} -> {edit['newText']}")
    assert snippet(edit["range"]) == snippet(c["range"])

# Palette: Ctrl+Space on a color lists replacements in the same format.
def complete(c):
    return send("textDocument/completion", {
        "textDocument": {"uri": uri}, "position": c["range"]["end"]})

for c in (colors[0], colors[8]):
    items = complete(c)["items"]
    assert len(items) > 30 and all(i["kind"] == 16 for i in items), items[:2]
    # First row opens the dialog: no-op edit + the pickColor command.
    if not HAS_PICKER:
        assert not any(i["label"].startswith("Pick") for i in items)
    else:
      first, items = items[0], items[1:]
      assert first["label"].startswith("Pick exact color"), first
      assert first["textEdit"]["newText"] == snippet(first["textEdit"]["range"]), first
      assert first["command"]["command"] == "zed-color-lsp.pickColor", first
      assert send("workspace/executeCommand", first["command"]) is None
      req = read()
      assert req["method"] == "workspace/applyEdit", req
      write({"jsonrpc": "2.0", "id": req["id"], "result": {"applied": True}})
      print(f"  Pick exact color row -> {req['params']['edit']['changes'][uri][0]['newText']}")
    assert all(snippet(i["textEdit"]["range"]) == snippet(c["range"]) for i in items)
    print(f"\npalette for {snippet(c['range'])}: {len(items)} items, e.g.")
    for i in items[:2] + items[10:11] + items[-3:-2]:
        print(f"  {i['label']:<22} {i['detail']}  doc={i.get('documentation')}")

# Cursor just before the color (where clicking the swatch leaves it): on the
# opening quote of '#f0a' and before '(' of a tuple. The edit then starts at
# the cursor and keeps the quote / character.
for c in (colors[1], colors[7]):
    st = c["range"]["start"]
    before = {"line": st["line"], "character": st["character"] - 1}
    items = send("textDocument/completion", {"textDocument": {"uri": uri}, "position": before})["items"]
    assert items, c
    e = items[0]["textEdit"]
    assert e["range"]["start"] == before, e
    line = lines[st["line"]]
    assert e["newText"].startswith(line[before["character"]]), e
    print(f"palette before {snippet(c['range'])}: {len(items)} items, first edit {e['newText']!r}")

# Right after an edit it's as-you-type completion: no palette.
text2 = text + "\n"
send("textDocument/didChange", {"textDocument": {"uri": uri, "version": 2},
                                "contentChanges": [{"text": text2}]}, notify=True)
assert complete(colors[0])["items"] == []
print("\nno palette right after typing")

# CSS: Zed's CSS server draws the swatches, so this server sends none, but
# Ctrl+Space still gives the palette on a CSS color.
css_uri = uri.replace(".py", ".css")
css = ".a { color: #1e90ff; }\n#add { border: 1px solid rgb(0 0 0 / 50%) }\n"
send("textDocument/didOpen", {"textDocument": {"uri": css_uri, "languageId": "css", "version": 1, "text": css}}, notify=True)
assert send("textDocument/documentColor", {"textDocument": {"uri": css_uri}}) == []
pal = send("textDocument/completion", {"textDocument": {"uri": css_uri}, "position": {"line": 0, "character": 18}})["items"]
assert len(pal) > 30, pal[:2]
print(f"\nCSS: no swatches, palette has {len(pal)} items, e.g. {pal[1]['label']}")

send("shutdown", None)
send("exit", None, notify=True)
proc.wait(timeout=5)
print("\nexit code", proc.returncode)
