# Color Picker for Zed

A color picker, a Ctrl+Space palette, format conversion and swatches for colors
in your code, in Zed. Works in **Python, JavaScript/TypeScript, Rust, Go, C/C++,
JSON, YAML, TOML, Markdown and CSS/SCSS/LESS**. It started as a replacement for two VS Code
extensions: `adinomic.pythoncolorpicker` (swatches) and
`dakshmiglani.hex-to-rgba` (hex ↔ rgba).

![Color swatches in a Python file in Zed](docs/swatches.png)

Zed extensions can't draw UI, so this is two parts:

| Part | Folder | What it is |
|---|---|---|
| Language server | `server/` | Native Rust binary `zed-color-lsp` (stdio LSP). Implements `textDocument/documentColor`, `textDocument/colorPresentation` and `textDocument/codeAction`. |
| Zed extension | repo root (`extension.toml`, `src/lib.rs`) | Rust → WASM. Registers the server as an **extra** server for each language, alongside the usual one (basedpyright, typescript-language-server, rust-analyzer, ...). |

## What it finds

| Language | Strings and comments | Code |
|---|---|---|
| Python | `"#rgb"`, `"#rgba"`, `"#rrggbb"`, `"#rrggbbaa"`, `rgb(…)`, `rgba(…)` | tuples `(255, 0, 0)` / `(255, 0, 0, 128)` / `(255, 0, 0, 0.5)`, `0xRRGGBB`, `rgb(…)` calls |
| JavaScript, TypeScript, TSX, Rust, Go, C, C++ | the same (`"…"`, `'…'`, `` `…` `` strings; `//` and `/* */` comments) | `0xRRGGBB`, `rgb(…)` calls |
| JSON, JSONC | the same, in strings | – |
| YAML, TOML, Markdown | hex and `rgb(…)`/`rgba(…)` anywhere in the text | – |
| CSS, SCSS, LESS | bare values: `color: #fff`, `rgb(0 0 0 / 50%)` (not id selectors like `#add`) | – |

`rgb()`/`rgba()` also take `100%` channels and CSS4 `rgb(255 0 0 / 50%)`, and
colors inside longer strings like `"color: #fff;"` count. Not colors: a Python
comment's own leading `#`, short all-digit issue references like `#1234`, JS
private fields like `#add`, and hex outside strings in C-like code.

Python tuples: the 4th value is alpha, **int = 0–255, float = 0–1**. Calls like
`f(1, 2, 3)` and 2-tuples are skipped. Any 3-tuple of ints 0–255 counts as a
color, as in the original extension, so `shape = (3, 224, 224)` also gets a
swatch.

In CSS, SCSS and LESS this server draws **no swatches**, because Zed's CSS
language server already does; it adds the palette, picker and conversions on
top. Colors written as `hsl()` or names (`rebeccapurple`) get the CSS server's
swatch but no palette or picker yet. HTML is not included. [color-highlight](https://github.com/huacnlee/color-lsp) also shows
swatches in many languages; with both installed you get two swatches per color
(turn one off per language with `"!color-picker-lsp"`, see below). This
extension adds the picker, palette and conversions.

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

The extension looks for the server in this order: `lsp.color-picker-lsp.binary.path`
in Zed settings, then `zed-color-lsp` on PATH, then the downloaded release.

## Develop

Needs Rust via rustup (the `wasm32-wasip2` target is added automatically).

```powershell
.\scripts\install-dev.ps1     # from the repo root
```

This (1) runs `cargo install --path server`, putting `zed-color-lsp.exe` in
`~\.cargo\bin` (on PATH, so your local build wins over the downloaded one), (2) builds the extension to `extension.wasm`, and
(3) links it into `%LOCALAPPDATA%\Zed\extensions\installed\color-picker-lsp`, which is
what `zed: install dev extension` does. A running Zed reloads it by itself. Use
`-SkipServer` to rebuild only the extension.

Alternative for step 2+3: install the server as above, then in Zed run
**`zed: install dev extension`** and pick this folder. After editing
`src/lib.rs`, use **Rebuild** on the extension in `zed: extensions` (Dev
section). After editing `server/`, rerun `cargo install --path server` and run
`editor: restart language server` in Zed (stop the running server first if
cargo says the exe is in use; Zed holds it open).

Uninstall: `zed: extensions` → Color LSP → Uninstall (or delete the
`installed\color-picker-lsp` link), then `cargo uninstall zed-color-lsp`.

## Zed settings (optional)

Nothing is required: Zed's default `language_servers` list for each language ends
with `"..."`, which enables extension servers like this one. To pin it or turn it
off for one language, edit `%APPDATA%\Zed\settings.json` (Python shown; keep
the defaults you see in `zed: open default settings`):

```jsonc
"languages": {
  "Python": {
    // add "!color-picker-lsp" instead to turn it off for Python
    "language_servers": ["basedpyright", "ruff", "color-picker-lsp", "!ty", "!pyrefly", "!pyright", "!pylsp", "..."]
  }
},
// optional: how swatches look: "inlay" (default), "background", "border", "none"
"lsp_document_colors": "inlay",
// optional: use a binary that isn't on PATH
"lsp": {
  "color-picker-lsp": { "binary": { "path": "C:\\path\\to\\zed-color-lsp.exe" } }
}
```

## Tests

```powershell
cd server; cargo test                                                          # detection + conversion unit tests
python tests\smoke.py                                                          # drives the installed binary over stdio (palette and Pick color included)
```

`examples/colors.py`, `examples/colors.ts` and `examples/colors.css` are samples with every supported
form; open them in Zed to check the swatches.

## Debug log

Create an empty `zed-color-lsp.log` next to the exe to make the server log
every request with its cursor position and result size. Delete the file to
stop logging (both take effect when the server restarts):

```powershell
New-Item $HOME\.cargo\bin\zed-color-lsp.log
```
