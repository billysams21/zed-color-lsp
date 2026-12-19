# zed-color-lsp

Color swatches, a Ctrl+Space palette, a color picker and format conversion for **Python in Zed**. It replaces two
retired VS Code extensions: `adinomic.pythoncolorpicker` (swatches) and
`dakshmiglani.hex-to-rgba` (hex ↔ rgba).

![Color swatches in a Python file in Zed](docs/swatches.png)

Zed extensions can't draw UI, so this is two parts:

| Part | Folder | What it is |
|---|---|---|
| Language server | `server/` | Native Rust binary `zed-color-lsp` (stdio LSP). Implements `textDocument/documentColor`, `textDocument/colorPresentation` and `textDocument/codeAction`. |
| Zed extension | repo root (`extension.toml`, `src/lib.rs`) | Rust → WASM. Registers the server for Python as an **extra** server, alongside basedpyright/ruff. |

## What it finds (Python)

| Where | Forms |
|---|---|
| strings | `"#rgb"`, `"#rgba"`, `"#rrggbb"`, `"#rrggbbaa"`, `rgb(…)`, `rgba(…)` (also `100%` channels and CSS4 `rgb(255 0 0 / 50%)`), including inside longer strings like `"color: #fff;"` |
| comments | the same, except a comment's own leading `#` and short all-digit refs like `#1234` |
| code | tuples `(255, 0, 0)`, `(255, 0, 0, 128)`, `(255, 0, 0, 0.5)`, int literals `0xRRGGBB`, `rgb(…)` calls |

A tuple's 4th value is alpha: **int = 0–255, float = 0–1**. Calls like `f(1, 2, 3)`
and 2-tuples are skipped. Any 3-tuple of ints 0–255 counts as a color, as in the
original extension, so `shape = (3, 224, 224)` also gets a swatch.

## Picking and converting colors

Zed draws the swatches but **does not open anything when you click one**
(feature request: zed-industries/zed#52208). Zed 1.33 has the
`colorPresentation` plumbing in its project layer, but nothing in the editor UI
calls it. So it works through the editor's own menus instead:

- **Ctrl+Space**: palette of nearby and basic colors, inside the editor.
- **Ctrl+.** (or the ⚡ at the start of the line): *Pick color…* (Windows color
  dialog for an exact color) and *Convert color to …*.

### Palette: Ctrl+Space (no extra window)

Click a swatch (or put the cursor anywhere on the color) and press **Ctrl+Space**. Zed's own
completion menu opens with a swatch on every row:

![Ctrl+Space palette in Zed](docs/palette.png)

- **Pick exact color…** (first row, Windows): opens the color dialog below,
  for a color the list doesn't have
- lighter/darker: the same hue and saturation at lightness 95% … 10%
- hue +30° … +330°
- saturation 100/75/50/25% and grayscale
- basic colors (Tailwind's 500 shades, white, black)

Each row is already in the color's own format (`"#…"`, `(r, g, b, a)`,
`0x…`, `rgb(… / 50%)`, with alpha kept). Enter replaces the color, and you can
type to filter. While you are typing, the palette doesn't pop up: completion
requests within 400 ms of an edit get nothing, because Zed sends as-you-type and
Ctrl+Space requests the same way. In code (tuples, `0x`), basedpyright's
suggestions can appear in the same menu. Inside strings the palette is usually
alone.

The menu is a plain list: it can't show a spectrum or take typed values, and
Zed doesn't reopen it after a choice. To fine-tune, press Enter and then
Ctrl+Space again (the list is rebuilt around the new color), or use the dialog.

### Pick color… (Windows)

![Pick color dialog](docs/picker.png)

The first Ctrl+Space row (or the first Ctrl+. code action) opens the **Windows color dialog** (spectrum, basic colors,
RGB/HSL fields), preselected to the current color and placed next to the mouse.
Press OK and the color is rewritten **in its own format**:

| Before | After picking 0, 255, 128 |
|---|---|
| `"#1e90ff"` / `"#FF6347"` | `"#00ff80"` / `"#00FF80"` |
| `"#00000080"` | `"#00ff8080"` (alpha kept) |
| `"rgba(255, 215, 0, 0.5)"` | `"rgba(0, 255, 128, 0.5)"` |
| `"rgb(255 0 0 / 50%)"` | `"rgb(0 255 128 / 50%)"` |
| `(255, 0, 0, 128)` / `(0, 0, 255, 0.5)` | `(0, 255, 128, 128)` / `(0, 255, 128, 0.5)` |
| `0x5865F2` | `0x00FF80` |

Limits: the dialog has no alpha slider, so alpha is kept as it was. It is a
separate window, not a popup on the swatch. Cancel changes nothing, and one
dialog opens at a time. Its 16 "custom colors" slots are remembered while the
server runs. The server answers Zed straight away and opens the dialog on its own
thread, so the editor never blocks. It sends the edit with `workspace/applyEdit`.
If you typed while the dialog was open, it finds the color again by its text.

### Convert color to …

```
"#1e90ff"   ->  Convert color to rgb(30, 144, 255)
                Convert color to rgba(30, 144, 255, 1)
                Convert color to (30, 144, 255)      # replaces the quotes too
                Convert color to 0x1E90FF
(255, 0, 0) ->  "#ff0000", "rgb(255, 0, 0)", "rgba(255, 0, 0, 1)", 0xFF0000
```

Rules: if a string holds only the color, converting to a tuple or `0x` replaces
the whole literal. A color in code becomes a quoted string when converted to
hex/rgb/rgba. A color inside a longer string or a comment is only offered
hex/rgb/rgba. Upper-case hex stays upper case. `colorPresentation` is still
implemented, so if Zed later adds a picker, it works without changes.

## Install

Until it is in Zed's extension registry, install it as a dev extension:
clone this repo, then in Zed run **`zed: install dev extension`** and pick the
folder. Zed needs Rust (rustup) to build the extension. You don't need to build
the server: on first use the extension downloads `zed-color-lsp` for your
platform (Windows, macOS, Linux; x86_64 or aarch64) from the
[latest release](https://github.com/billysams21/zed-color-lsp/releases/latest),
and updates it when a new release comes out.

The extension looks for the server in this order: `lsp.color-lsp.binary.path`
in Zed settings, then `zed-color-lsp` on PATH, then the downloaded release.

## Develop

Needs Rust via rustup (the `wasm32-wasip2` target is added automatically).

```powershell
.\scripts\install-dev.ps1     # from the repo root
```

This (1) runs `cargo install --path server`, putting `zed-color-lsp.exe` in
`~\.cargo\bin` (on PATH, so your local build wins over the downloaded one), (2) builds the extension to `extension.wasm`, and
(3) links it into `%LOCALAPPDATA%\Zed\extensions\installed\color-lsp`, which is
what `zed: install dev extension` does. A running Zed reloads it by itself. Use
`-SkipServer` to rebuild only the extension.

Alternative for step 2+3: install the server as above, then in Zed run
**`zed: install dev extension`** and pick this folder. After editing
`src/lib.rs`, use **Rebuild** on the extension in `zed: extensions` (Dev
section). After editing `server/`, rerun `cargo install --path server` and run
`editor: restart language server` in Zed (stop the running server first if
cargo says the exe is in use; Zed holds it open).

Uninstall: `zed: extensions` → Color LSP → Uninstall (or delete the
`installed\color-lsp` link), then `cargo uninstall zed-color-lsp`.

## Releasing

1. Bump `version` in `extension.toml`, `Cargo.toml` and `server/Cargo.toml`
   (all three must match), then run `cargo build` in the root and in `server/`
   so both `Cargo.lock` files pick up the new version, and commit.
2. Tag and push: `git tag v0.2.0` and `git push origin v0.2.0`.
3. [`.github/workflows/release.yml`](.github/workflows/release.yml) checks that the
   tag matches the three versions, builds the server for 6 platforms and
   publishes a GitHub Release with `zed-color-lsp-<os>-<arch>.<zip|tar.gz>`.
   Installed extensions pick up the new server on their next start.
4. To publish to (or update in) Zed's extension registry: open a PR against
   [zed-industries/extensions](https://github.com/zed-industries/extensions)
   that adds or moves the `extensions/color-lsp` submodule to the tagged commit,
   with the same `version` in its `extensions.toml`. See Zed's
   [publishing guide](https://zed.dev/docs/extensions/publishing/publishing-guide).

[`ci.yml`](.github/workflows/ci.yml) runs the unit and stdio tests on Windows,
macOS and Linux, and builds the extension to WebAssembly, on every push.

## Zed settings (optional)

Nothing is required: Zed's default for Python is
`["basedpyright", "ruff", "!ty", "!pyrefly", "!pyright", "!pylsp", "..."]`, and the trailing `"..."`
already enables extension servers like this one. To pin it explicitly without
losing the defaults, add to `%APPDATA%\Zed\settings.json`:

```jsonc
"languages": {
  "Python": {
    "language_servers": ["basedpyright", "ruff", "color-lsp", "!ty", "!pyrefly", "!pyright", "!pylsp", "..."]
  }
},
// optional: how swatches look: "inlay" (default), "background", "border", "none"
"lsp_document_colors": "inlay",
// optional: use a binary that isn't on PATH
"lsp": {
  "color-lsp": { "binary": { "path": "C:\\path\\to\\zed-color-lsp.exe" } }
}
```

To turn it off for Python, add `"!color-lsp"` to that list.

## Tests

```powershell
cd server; cargo test                                                          # detection + conversion unit tests
python tests\smoke.py                                                          # drives the installed binary over stdio (palette and Pick color included)
```

`examples/colors.py` is a sample with every supported form; open it in Zed to
check the swatches.

## Debug log

Create an empty `zed-color-lsp.log` next to the exe to make the server log
every request with its cursor position and result size. Delete the file to
stop logging (both take effect when the server restarts):

```powershell
New-Item $HOME\.cargo\bin\zed-color-lsp.log
```

## Other languages

The server already scans any document as plain text (hex and `rgb()`/`rgba()`).
To use it for JS/TS, JSON or Markdown, add those languages to `languages = [...]`
in `extension.toml` and rebuild. Not done by default, because CSS already has its
own swatches in Zed.
