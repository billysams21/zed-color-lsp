//! Finding colors in source text and rewriting them in other formats.
//!
//! All offsets are byte offsets into the document. Every match starts and
//! ends on an ASCII character, so the offsets are always char boundaries.

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    /// 0.0 ..= 1.0
    pub a: f32,
}

impl Rgba {
    pub fn alpha_u8(&self) -> u8 {
        (self.a.clamp(0.0, 1.0) * 255.0).round() as u8
    }
    pub fn opaque(&self) -> bool {
        self.alpha_u8() == 255
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    /// `#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa`
    Hex,
    /// `rgb(255, 0, 0)`
    Rgb,
    /// `rgba(255, 0, 0, 0.5)`
    Rgba,
    /// `(255, 0, 0)` / `(255, 0, 0, 128)`
    Tuple,
    /// `0xFF0000`
    HexInt,
}

impl Format {
    pub const ALL: [Format; 5] = [Format::Hex, Format::Rgb, Format::Rgba, Format::Tuple, Format::HexInt];

    /// Forms that live inside a string (or a comment); the others are code.
    fn is_string_form(self) -> bool {
        matches!(self, Format::Hex | Format::Rgb | Format::Rgba)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Context {
    /// The color is the entire content of a string literal, e.g. `"#ff0000"`.
    /// Converting to a code form replaces the literal including its quotes.
    WholeString { literal_start: usize, literal_end: usize },
    /// Part of a longer string, a comment, or plain text: only string forms.
    Text,
    /// Bare code, e.g. `(255, 0, 0)` or `0xFF0000`: string forms get quoted.
    Code,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Found {
    pub start: usize,
    pub end: usize,
    pub color: Rgba,
    pub format: Format,
    pub context: Context,
    /// Hex digits were written in upper case; conversions keep that style.
    pub upper: bool,
    /// Whether the language has `(r, g, b)` tuples (Python only).
    pub tuple_ok: bool,
    /// Whether the language has `0xRRGGBB` int literals (not JSON or text).
    pub hex_int_ok: bool,
}

impl Found {
    /// The span a cursor can be in to get code actions for this color.
    pub fn action_span(&self) -> (usize, usize) {
        match self.context {
            Context::WholeString { literal_start, literal_end } => (literal_start, literal_end),
            _ => (self.start, self.end),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conversion {
    pub label: String,
    pub start: usize,
    pub end: usize,
    pub new_text: String,
}

// ---------------------------------------------------------------- detection

/// How a language is scanned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Flavor {
    /// Strings, `#` comments, code with tuples and `0x` ints.
    Python,
    /// `"`/`'`/`` ` `` strings, `//` and `/* */` comments, code with `0x` ints.
    CLike,
    /// Lexed like CLike, but has no code forms to convert to.
    Json,
    /// No lexing: hex and rgb() anywhere (YAML, TOML, Markdown, ...).
    Text,
    /// CSS/SCSS/LESS: bare colors in declaration values (`color: #fff`).
    Css,
}

fn flavor(language_id: &str) -> Flavor {
    match language_id.to_ascii_lowercase().as_str() {
        "python" => Flavor::Python,
        "css" | "scss" | "less" => Flavor::Css,
        "json" | "jsonc" | "json5" => Flavor::Json,
        "javascript" | "javascriptreact" | "typescript" | "typescriptreact" | "rust" | "go"
        | "c" | "cpp" | "java" | "kotlin" | "swift" | "csharp" | "dart" => Flavor::CLike,
        _ => Flavor::Text,
    }
}

/// Find every color in `text`. `language_id` is the LSP language id; it
/// decides which parts of the file are strings, comments and code.
pub fn find_colors(text: &str, language_id: &str) -> Vec<Found> {
    let mut out = Vec::new();
    let fl = flavor(language_id);
    match fl {
        Flavor::Python => scan_regions(text, lex_python(text), true, &mut out),
        Flavor::CLike | Flavor::Json => scan_regions(text, lex_clike(text), false, &mut out),
        Flavor::Text => {
            find_hashes(text, 0, text.len(), false, true, &mut out);
            find_rgb_funcs(text, 0, text.len(), Context::Text, &mut out);
        }
        Flavor::Css => scan_css(text, &mut out),
    }
    for f in &mut out {
        f.tuple_ok = fl == Flavor::Python;
        f.hex_int_ok = matches!(fl, Flavor::Python | Flavor::CLike);
    }
    out.sort_by_key(|f| f.start);
    // Drop overlaps (keep the first).
    let mut last_end = 0;
    out.retain(|f| {
        if f.start < last_end {
            return false;
        }
        last_end = f.end;
        true
    });
    out
}

/// Whether the editor should get swatches from this server. CSS-family
/// languages already have them from Zed's CSS language server, so there this
/// server only adds the palette, picker and conversions.
pub fn draws_swatches(language_id: &str) -> bool {
    flavor(language_id) != Flavor::Css
}

/// CSS colors are bare values: `color: #fff`, `background: rgb(0 0 0 / 50%)`.
/// A `#abc` is only a color inside a declaration value (after `:` within
/// `{ ... }`); elsewhere it is an id selector like `#add { ... }`.
fn scan_css(text: &str, out: &mut Vec<Found>) {
    let b = text.as_bytes();
    // in_value[i]: byte i sits in a declaration value. Comments and strings
    // are skipped by the lexer below, so this rough pass is enough.
    let mut in_value = vec![false; b.len()];
    let (mut depth, mut value) = (0usize, false);
    for (i, &c) in b.iter().enumerate() {
        match c {
            b'{' => {
                depth += 1;
                value = false;
            }
            b'}' => {
                depth = depth.saturating_sub(1);
                value = false;
            }
            b';' => value = false,
            b':' if depth > 0 => value = true,
            _ => {}
        }
        in_value[i] = value;
    }
    for region in lex_clike(text) {
        match region {
            Region::Code { start, end } => {
                let first = out.len();
                find_hashes(text, start, end, false, false, out);
                let mut k = first;
                while k < out.len() {
                    if in_value[out[k].start] {
                        k += 1;
                    } else {
                        out.remove(k);
                    }
                }
                find_rgb_funcs(text, start, end, Context::Text, out);
            }
            Region::Comment { start, end } => {
                find_hashes(text, start, end, false, true, out);
                find_rgb_funcs(text, start, end, Context::Text, out);
            }
            Region::Str { .. } => {}
        }
    }
}

/// Colors in lexed regions. Hex lives in strings and comments; code has
/// `0x` ints, `rgb()` calls and (Python) tuples.
fn scan_regions(text: &str, regions: Vec<Region>, tuples: bool, out: &mut Vec<Found>) {
    for region in regions {
        match region {
            Region::Code { start, end } => {
                if tuples {
                    find_tuples(text, start, end, out);
                }
                find_hex_ints(text, start, end, out);
                find_rgb_funcs(text, start, end, Context::Code, out);
            }
            Region::Comment { start, end } => {
                find_hashes(text, start, end, true, true, out);
                find_rgb_funcs(text, start, end, Context::Text, out);
            }
            Region::Str { literal_start, content_start, content_end, literal_end } => {
                let first = out.len();
                find_hashes(text, content_start, content_end, false, false, out);
                find_rgb_funcs(text, content_start, content_end, Context::Text, out);
                for f in &mut out[first..] {
                    if f.start == content_start && f.end == content_end {
                        f.context = Context::WholeString { literal_start, literal_end };
                    }
                }
                // "#123" on its own or after `border:` is a color; after plain
                // words ("see #1234") it is an issue number.
                let mut k = first;
                while k < out.len() {
                    let f = &out[k];
                    let bytes = text.as_bytes();
                    let digits = &bytes[f.start + 1..f.end];
                    let short_number = f.format == Format::Hex
                        && digits.len() <= 4
                        && digits.iter().all(u8::is_ascii_digit);
                    let css_like = bytes[content_start..f.start]
                        .iter()
                        .rev()
                        .find(|c| !c.is_ascii_whitespace())
                        .is_some_and(|c| b":(,=".contains(c));
                    if short_number && f.context == Context::Text && !css_like {
                        out.remove(k);
                    } else {
                        k += 1;
                    }
                }
            }
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Region {
    Code { start: usize, end: usize },
    Comment { start: usize, end: usize },
    Str { literal_start: usize, content_start: usize, content_end: usize, literal_end: usize },
}

fn is_ident(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// Split Python source into code, comment and string-literal regions. Not a
/// full tokenizer, but it handles prefixes (r, b, f, u, rb, ...), triple
/// quotes and backslash escapes, which is all color detection needs.
fn lex_python(text: &str) -> Vec<Region> {
    let b = text.as_bytes();
    let n = b.len();
    let mut out = Vec::new();
    let mut code_start = 0;
    let mut i = 0;
    while i < n {
        let c = b[i];
        if c == b'#' {
            let end = b[i..].iter().position(|&x| x == b'\n').map_or(n, |p| i + p);
            out.push(Region::Code { start: code_start, end: i });
            out.push(Region::Comment { start: i, end });
            i = end;
            code_start = i;
        } else if c == b'"' || c == b'\'' {
            // String prefix: up to two of r/b/f/u/t, not glued to an identifier.
            let mut p = i;
            while p > code_start && i - p < 2 && b"rRbBfFuUtT".contains(&b[p - 1]) {
                p -= 1;
            }
            if p < i && p > 0 && is_ident(b[p - 1]) {
                p = i;
            }
            let triple = i + 2 < n && b[i + 1] == c && b[i + 2] == c;
            let qlen = if triple { 3 } else { 1 };
            let content_start = i + qlen;
            let mut j = content_start;
            let (content_end, literal_end) = loop {
                if j >= n {
                    break (n, n);
                }
                if b[j] == b'\\' {
                    j += 2;
                    continue;
                }
                if triple {
                    if j + 2 < n && b[j] == c && b[j + 1] == c && b[j + 2] == c {
                        break (j, j + 3);
                    }
                } else if b[j] == b'\n' {
                    break (j, j); // unterminated single-line string
                } else if b[j] == c {
                    break (j, j + 1);
                }
                j += 1;
            };
            out.push(Region::Code { start: code_start, end: p });
            out.push(Region::Str { literal_start: p, content_start, content_end, literal_end });
            i = literal_end;
            code_start = i;
        } else {
            i += 1;
        }
    }
    out.push(Region::Code { start: code_start, end: n });
    out.retain(|r| !matches!(r, Region::Code { start, end } if start >= end));
    out
}

/// Split C-family source (JS/TS, Rust, Go, C, JSON, ...) into code,
/// comment and string regions: `//` and `/* */` comments, `"`, `'` and
/// `` ` `` strings (backticks may span lines). A Rust lifetime like `'a`
/// is misread as a string up to the end of the line at worst.
fn lex_clike(text: &str) -> Vec<Region> {
    let b = text.as_bytes();
    let n = b.len();
    let mut out = Vec::new();
    let mut code_start = 0;
    let mut i = 0;
    while i < n {
        let c = b[i];
        let next = b.get(i + 1).copied();
        if c == b'/' && (next == Some(b'/') || next == Some(b'*')) {
            let end = if next == Some(b'/') {
                b[i..].iter().position(|&x| x == b'\n').map_or(n, |p| i + p)
            } else {
                text[i + 2..].find("*/").map_or(n, |p| i + 2 + p + 2)
            };
            out.push(Region::Code { start: code_start, end: i });
            out.push(Region::Comment { start: i, end });
            i = end;
            code_start = i;
        } else if c == b'"' || c == b'\'' || c == b'`' {
            let content_start = i + 1;
            let mut j = content_start;
            let (content_end, literal_end) = loop {
                if j >= n {
                    break (n, n);
                }
                if b[j] == b'\\' {
                    j += 2;
                    continue;
                }
                if c != b'`' && b[j] == b'\n' {
                    break (j, j); // unterminated single-line string
                }
                if b[j] == c {
                    break (j, j + 1);
                }
                j += 1;
            };
            out.push(Region::Code { start: code_start, end: i });
            out.push(Region::Str { literal_start: i, content_start, content_end, literal_end });
            i = literal_end.max(i + 1);
            code_start = i;
        } else {
            i += 1;
        }
    }
    out.push(Region::Code { start: code_start, end: n });
    out.retain(|r| !matches!(r, Region::Code { start, end } if start >= end));
    out
}

fn hex_val(c: u8) -> u8 {
    match c {
        b'0'..=b'9' => c - b'0',
        b'a'..=b'f' => c - b'a' + 10,
        b'A'..=b'F' => c - b'A' + 10,
        _ => 0,
    }
}

fn parse_hex_digits(d: &[u8]) -> Option<Rgba> {
    let pair = |i: usize| hex_val(d[i]) * 16 + hex_val(d[i + 1]);
    let single = |i: usize| hex_val(d[i]) * 17;
    let (r, g, b, a) = match d.len() {
        3 => (single(0), single(1), single(2), 255),
        4 => (single(0), single(1), single(2), single(3)),
        6 => (pair(0), pair(2), pair(4), 255),
        8 => (pair(0), pair(2), pair(4), pair(6)),
        _ => return None,
    };
    Some(Rgba { r, g, b, a: a as f32 / 255.0 })
}

/// `#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa`.
/// `skip_leading`: the `#` at `s` starts a Python comment, not a color.
/// `no_short_numbers`: `#123` / `#1234` are issue references, not colors.
fn find_hashes(
    text: &str,
    s: usize,
    e: usize,
    skip_leading: bool,
    no_short_numbers: bool,
    out: &mut Vec<Found>,
) {
    let b = text.as_bytes();
    let mut i = s;
    while i < e {
        if b[i] != b'#' {
            i += 1;
            continue;
        }
        let mut j = i + 1;
        while j < e && b[j].is_ascii_hexdigit() {
            j += 1;
        }
        let digits = &b[i + 1..j];
        let boundary = j == e || !is_ident(b[j]);
        let mut ok = boundary && matches!(digits.len(), 3 | 4 | 6 | 8);
        if (skip_leading && i == s)
            || (no_short_numbers && digits.len() <= 4 && digits.iter().all(u8::is_ascii_digit))
        {
            ok = false;
        }
        if ok {
            if let Some(color) = parse_hex_digits(digits) {
                out.push(Found {
                    start: i,
                    end: j,
                    color,
                    format: Format::Hex,
                    context: Context::Text,
                    upper: digits.iter().any(u8::is_ascii_uppercase),
                    tuple_ok: false,
                    hex_int_ok: false,
                });
            }
        }
        i = j.max(i + 1);
    }
}

/// `0xRRGGBB` integer literals in code.
fn find_hex_ints(text: &str, s: usize, e: usize, out: &mut Vec<Found>) {
    let b = text.as_bytes();
    let mut i = s;
    while i + 1 < e {
        if b[i] == b'0' && (b[i + 1] == b'x' || b[i + 1] == b'X') && (i == 0 || !is_ident(b[i - 1])) {
            let mut j = i + 2;
            while j < e && b[j].is_ascii_hexdigit() {
                j += 1;
            }
            let digits = &b[i + 2..j];
            if digits.len() == 6 && (j == e || !is_ident(b[j])) {
                if let Some(color) = parse_hex_digits(digits) {
                    out.push(Found {
                        start: i,
                        end: j,
                        color,
                        format: Format::HexInt,
                        context: Context::Code,
                        upper: !digits.iter().any(u8::is_ascii_lowercase),
                        tuple_ok: false,
                        hex_int_ok: false,
                    });
                }
            }
            i = j;
        } else {
            i += 1;
        }
    }
}

fn parse_channel(tok: &str) -> Option<u8> {
    let v = if let Some(p) = tok.strip_suffix('%') {
        let f: f64 = p.trim().parse().ok()?;
        if !(0.0..=100.0).contains(&f) {
            return None;
        }
        f * 2.55
    } else {
        let f: f64 = tok.parse().ok()?;
        if !(0.0..=255.0).contains(&f) {
            return None;
        }
        f
    };
    Some(v.round() as u8)
}

fn parse_alpha(tok: &str) -> Option<f32> {
    let v = if let Some(p) = tok.strip_suffix('%') {
        p.trim().parse::<f32>().ok()? / 100.0
    } else {
        tok.parse::<f32>().ok()?
    };
    (0.0..=1.0).contains(&v).then_some(v)
}

/// Arguments of `rgb(...)` / `rgba(...)`: `255, 0, 0`, `255, 0, 0, .5`,
/// `100%, 0%, 0%` or CSS4 `255 0 0 / 50%`.
fn parse_rgb_args(inner: &str) -> Option<Rgba> {
    let (main, slash_alpha) = match inner.split_once('/') {
        Some((m, a)) => (m, Some(a.trim())),
        None => (inner, None),
    };
    let toks: Vec<&str> = if main.contains(',') {
        main.split(',').map(str::trim).collect()
    } else {
        main.split_whitespace().collect()
    };
    if toks.iter().any(|t| t.is_empty()) {
        return None;
    }
    let alpha_tok = match (toks.len(), slash_alpha) {
        (3, a) => a,
        (4, None) => Some(toks[3]),
        _ => return None,
    };
    Some(Rgba {
        r: parse_channel(toks[0])?,
        g: parse_channel(toks[1])?,
        b: parse_channel(toks[2])?,
        a: match alpha_tok {
            Some(t) => parse_alpha(t)?,
            None => 1.0,
        },
    })
}

/// `rgb(...)` / `rgba(...)`, case-insensitive, on one line.
fn find_rgb_funcs(text: &str, s: usize, e: usize, context: Context, out: &mut Vec<Found>) {
    let b = text.as_bytes();
    let mut i = s;
    while i + 4 <= e {
        let starts_rgb = b[i..i + 3].eq_ignore_ascii_case(b"rgb") && (i == 0 || !is_ident(b[i - 1]));
        if !starts_rgb {
            i += 1;
            continue;
        }
        let mut k = i + 3;
        let has_a = k < e && (b[k] == b'a' || b[k] == b'A');
        if has_a {
            k += 1;
        }
        if k >= e || b[k] != b'(' {
            i += 1;
            continue;
        }
        let close = b[k + 1..e]
            .iter()
            .take(80)
            .position(|&x| x == b')' || x == b'\n' || x == b'(')
            .map(|p| k + 1 + p);
        if let Some(c) = close.filter(|&c| b[c] == b')') {
            if let Some(color) = parse_rgb_args(&text[k + 1..c]) {
                out.push(Found {
                    start: i,
                    end: c + 1,
                    color,
                    format: if has_a { Format::Rgba } else { Format::Rgb },
                    context,
                    upper: false,
                    tuple_ok: false,
                    hex_int_ok: false,
                });
                i = c + 1;
                continue;
            }
        }
        i += 1;
    }
}

/// 3/4-tuples of ints in code: `(255, 0, 0)`, `(255, 0, 0, 128)`,
/// `(255, 0, 0, 0.5)`. A float 4th value is alpha 0-1, an int is 0-255.
/// `f(1, 2, 3)` and `x[...](...)` are calls, not tuples, so a `(` glued to
/// an identifier, `)` or `]` is skipped.
fn find_tuples(text: &str, s: usize, e: usize, out: &mut Vec<Found>) {
    let b = text.as_bytes();
    for i in s..e {
        if b[i] != b'(' {
            continue;
        }
        if i > 0 && (is_ident(b[i - 1]) || matches!(b[i - 1], b')' | b']' | b'.')) {
            continue;
        }
        let Some(close) = b[i + 1..e]
            .iter()
            .take(64)
            .position(|&x| matches!(x, b')' | b'(' | b'\n'))
            .map(|p| i + 1 + p)
        else {
            continue;
        };
        if b[close] != b')' {
            continue;
        }
        let parts: Vec<&str> = text[i + 1..close].split(',').map(str::trim).collect();
        if !(parts.len() == 3 || parts.len() == 4) {
            continue;
        }
        let int8 = |t: &str| -> Option<u8> {
            if t.is_empty() || t.len() > 3 || !t.bytes().all(|c| c.is_ascii_digit()) {
                return None;
            }
            t.parse::<u16>().ok().filter(|v| *v <= 255).map(|v| v as u8)
        };
        let (Some(r), Some(g), Some(bb)) = (int8(parts[0]), int8(parts[1]), int8(parts[2])) else {
            continue;
        };
        let a = match parts.get(3) {
            None => 1.0,
            Some(t) => {
                if let Some(v) = int8(t) {
                    v as f32 / 255.0
                } else if t.contains('.') && t.bytes().all(|c| c.is_ascii_digit() || c == b'.') {
                    match t.parse::<f32>() {
                        Ok(v) if (0.0..=1.0).contains(&v) => v,
                        _ => continue,
                    }
                } else {
                    continue;
                }
            }
        };
        out.push(Found {
            start: i,
            end: close + 1,
            color: Rgba { r, g, b: bb, a },
            format: Format::Tuple,
            context: Context::Code,
            upper: false,
            tuple_ok: false,
            hex_int_ok: false,
        });
    }
}

// --------------------------------------------------------------- formatting

fn fmt_alpha(a: f32) -> String {
    let s = format!("{:.3}", a.clamp(0.0, 1.0));
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s.is_empty() { "0".into() } else { s.into() }
}

/// Render `c` in `format`, or `None` where the format can't hold the alpha.
pub fn format_color(c: Rgba, format: Format, upper: bool) -> Option<String> {
    let (r, g, b, a8) = (c.r, c.g, c.b, c.alpha_u8());
    let s = match format {
        Format::Hex => {
            let s = if c.opaque() {
                format!("#{r:02x}{g:02x}{b:02x}")
            } else {
                format!("#{r:02x}{g:02x}{b:02x}{a8:02x}")
            };
            if upper { s.to_ascii_uppercase() } else { s }
        }
        Format::Rgb if c.opaque() => format!("rgb({r}, {g}, {b})"),
        Format::Rgb => return None,
        Format::Rgba => format!("rgba({r}, {g}, {b}, {})", fmt_alpha(c.a)),
        Format::Tuple if c.opaque() => format!("({r}, {g}, {b})"),
        Format::Tuple => format!("({r}, {g}, {b}, {a8})"),
        Format::HexInt if c.opaque() => format!("0x{r:02X}{g:02X}{b:02X}"),
        Format::HexInt => return None,
    };
    Some(s)
}

/// The rewrites offered for `found`, rendering `color` (normally
/// `found.color`; the picked color for colorPresentation). With
/// `include_current`, the format already in the text is listed first even
/// when nothing would change, as colorPresentation expects.
pub fn conversions(text: &str, found: &Found, color: Rgba, include_current: bool) -> Vec<Conversion> {
    let mut formats: Vec<Format> = vec![found.format];
    formats.extend(Format::ALL.iter().copied().filter(|f| *f != found.format));
    let mut out: Vec<Conversion> = Vec::new();
    for format in formats {
        let upper = found.upper && matches!(format, Format::Hex | Format::HexInt)
            || (format == Format::HexInt && found.format != Format::HexInt);
        if (format == Format::Tuple && !found.tuple_ok) || (format == Format::HexInt && !found.hex_int_ok) {
            continue;
        }
        let Some(body) = format_color(color, format, upper) else { continue };
        let (start, end, new_text) = match found.context {
            Context::Text => {
                if !format.is_string_form() {
                    continue;
                }
                (found.start, found.end, body)
            }
            Context::WholeString { literal_start, literal_end } => {
                if format.is_string_form() {
                    (found.start, found.end, body)
                } else {
                    (literal_start, literal_end, body)
                }
            }
            Context::Code => {
                if format.is_string_form() {
                    (found.start, found.end, format!("\"{body}\""))
                } else {
                    (found.start, found.end, body)
                }
            }
        };
        let unchanged = text.get(start..end) == Some(new_text.as_str());
        if unchanged && !(include_current && format == found.format) {
            continue;
        }
        if out.iter().any(|c| c.new_text == new_text) {
            continue;
        }
        out.push(Conversion { label: new_text.clone(), start, end, new_text });
    }
    out
}

/// The text that replaces `found` (at `found.start..found.end`) after picking
/// a new RGB: same format, same hex case, original alpha kept (the picker has
/// no alpha). A tuple written with a float alpha keeps it verbatim.
pub fn repaint(text: &str, found: &Found, (r, g, b): (u8, u8, u8)) -> String {
    let color = Rgba { r, g, b, a: found.color.a };
    if found.format == Format::Tuple {
        let inner = text[found.start..found.end].trim_start_matches('(').trim_end_matches(')');
        if let Some(alpha) = inner.split(',').nth(3).map(str::trim).filter(|a| a.contains('.')) {
            return format!("({r}, {g}, {b}, {alpha})");
        }
    }
    if matches!(found.format, Format::Rgb | Format::Rgba) {
        // CSS4 `rgb(255 0 0 / 50%)`: keep the syntax and the alpha as written.
        let orig = &text[found.start..found.end];
        if let (Some(open), Some((_, alpha))) = (orig.find('('), orig.split_once('/')) {
            let alpha = alpha.trim_end_matches(')').trim();
            return format!("{}{r} {g} {b} / {alpha})", &orig[..=open]);
        }
    }
    format_color(color, found.format, found.upper)
        .or_else(|| format_color(color, Format::Hex, found.upper))
        .unwrap()
}

// ------------------------------------------------------------------ palette

/// RGB (0-255) -> HSL (h in degrees 0..360, s and l in 0..=1).
pub fn rgb_to_hsl((r, g, b): (u8, u8, u8)) -> (f64, f64, f64) {
    let (r, g, b) = (r as f64 / 255.0, g as f64 / 255.0, b as f64 / 255.0);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let l = (max + min) / 2.0;
    let d = max - min;
    if d == 0.0 {
        return (0.0, 0.0, l);
    }
    let s = d / (1.0 - (2.0 * l - 1.0).abs());
    let h = if max == r {
        60.0 * (((g - b) / d).rem_euclid(6.0))
    } else if max == g {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    };
    (h, s.clamp(0.0, 1.0), l)
}

pub fn hsl_to_rgb(h: f64, s: f64, l: f64) -> (u8, u8, u8) {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let hp = h.rem_euclid(360.0) / 60.0;
    let x = c * (1.0 - (hp.rem_euclid(2.0) - 1.0).abs());
    let (r, g, b) = match hp as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    let ch = |v: f64| ((v + m).clamp(0.0, 1.0) * 255.0).round() as u8;
    (ch(r), ch(g), ch(b))
}

/// A fixed set of everyday colors (Tailwind's 500 shades plus black/white).
const BASICS: [(&str, u32); 19] = [
    ("red", 0xef4444), ("orange", 0xf97316), ("amber", 0xf59e0b), ("yellow", 0xeab308),
    ("lime", 0x84cc16), ("green", 0x22c55e), ("emerald", 0x10b981), ("teal", 0x14b8a6),
    ("cyan", 0x06b6d4), ("sky", 0x0ea5e9), ("blue", 0x3b82f6), ("indigo", 0x6366f1),
    ("violet", 0x8b5cf6), ("purple", 0xa855f7), ("pink", 0xec4899), ("rose", 0xf43f5e),
    ("slate", 0x64748b), ("white", 0xffffff), ("black", 0x000000),
];

/// Colors to offer in place of `c`, with a short description each, in
/// display order: lighter/darker, hue rotations, saturation, basics.
/// Entries equal to `c` (and duplicates) are left out.
pub fn palette(c: (u8, u8, u8)) -> Vec<(String, (u8, u8, u8))> {
    let (h, s, l) = rgb_to_hsl(c);
    let mut out: Vec<(String, (u8, u8, u8))> = Vec::new();
    for pct in [95, 90, 80, 70, 60, 50, 40, 30, 20, 10] {
        let rel = if (pct as f64) / 100.0 > l + 0.005 { "lighter" } else { "darker" };
        out.push((format!("{rel} \u{00b7} lightness {pct}%"), hsl_to_rgb(h, s, pct as f64 / 100.0)));
    }
    if s > 0.0 {
        for step in 1..12 {
            let deg = step * 30;
            out.push((format!("hue +{deg}\u{00b0}"), hsl_to_rgb(h + deg as f64, s, l)));
        }
    }
    for pct in [100, 75, 50, 25, 0] {
        let what = if pct == 0 { "grayscale".to_string() } else { format!("saturation {pct}%") };
        out.push((what, hsl_to_rgb(h, pct as f64 / 100.0, l)));
    }
    for (name, v) in BASICS {
        out.push((name.to_string(), ((v >> 16) as u8, (v >> 8) as u8, v as u8)));
    }
    let mut seen = vec![c];
    out.retain(|(_, rgb)| {
        if seen.contains(rgb) {
            return false;
        }
        seen.push(*rgb);
        true
    });
    out
}

// -------------------------------------------------------------------- tests

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(src: &str) -> Vec<String> {
        find_colors(src, "python").iter().map(|f| src[f.start..f.end].to_string()).collect()
    }

    #[test]
    fn finds_python_colors() {
        let src = r##"
RED = "#ff0000"           # primary: #00FF00
SHORT = '#abc'
ALPHA = "#ff000080"
CSS = "color: rgba(0, 128, 255, 0.5); border: #123456"
TUP = (255, 128, 0)
TUP4 = (255, 128, 0, 0.25)
INT = 0x1E90FF
call(1, 2, 3)
"##;
        assert_eq!(
            texts(src),
            vec![
                "#ff0000",
                "#00FF00",
                "#abc",
                "#ff000080",
                "rgba(0, 128, 255, 0.5)",
                "#123456",
                "(255, 128, 0)",
                "(255, 128, 0, 0.25)",
                "0x1E90FF",
            ]
        );
    }

    #[test]
    fn skips_false_positives() {
        // comment-leading `#`, issue numbers, words, calls, non-colors
        let src = "#facade\n# see #1234 and #add\nx = f(1, 2, 3)\ny = (1, 2)\nz = (300, 0, 0)\nw = '#abcde'\n";
        assert_eq!(texts(src), vec!["#add"]);
    }

    #[test]
    fn contexts() {
        let src = "a = \"#ff0000\"\nb = 'x #00ff00'\nc = (1, 2, 3)\n";
        let f = find_colors(src, "python");
        assert!(matches!(f[0].context, Context::WholeString { literal_start: 4, literal_end: 13 }));
        assert_eq!(f[1].context, Context::Text);
        assert_eq!(f[2].context, Context::Code);
    }

    #[test]
    fn triple_and_prefixed_strings() {
        let src = "s = f'''\n#ff0000 {x}\n'''\nt = rb\"#0f0\"\n";
        assert_eq!(texts(src), vec!["#ff0000", "#0f0"]);
    }

    #[test]
    fn converts_whole_string_hex() {
        let src = "a = \"#ff000080\"";
        let f = find_colors(src, "python")[0];
        let c: Vec<String> = conversions(src, &f, f.color, false).into_iter().map(|c| c.new_text).collect();
        assert_eq!(c, vec!["rgba(255, 0, 0, 0.502)", "(255, 0, 0, 128)"]);
        // tuple conversion replaces the quotes too
        let t = conversions(src, &f, f.color, false).pop().unwrap();
        assert_eq!((t.start, t.end), (4, 15));
    }

    #[test]
    fn converts_tuple_to_quoted_strings() {
        let src = "c = (30, 144, 255)";
        let f = find_colors(src, "python")[0];
        let c: Vec<String> = conversions(src, &f, f.color, false).into_iter().map(|c| c.new_text).collect();
        assert_eq!(c, vec!["\"#1e90ff\"", "\"rgb(30, 144, 255)\"", "\"rgba(30, 144, 255, 1)\"", "0x1E90FF"]);
    }

    #[test]
    fn rgb_variants() {
        assert_eq!(parse_rgb_args("255 0 0 / 50%"), Some(Rgba { r: 255, g: 0, b: 0, a: 0.5 }));
        assert_eq!(parse_rgb_args("100%, 0%, 0%"), Some(Rgba { r: 255, g: 0, b: 0, a: 1.0 }));
        assert_eq!(parse_rgb_args("1, 2"), None);
    }

    #[test]
    fn repaint_keeps_format() {
        let cases = [
            ("x = '#FF0000'", "#00FF80"),
            ("x = '#f00a'", "#00ff80aa"),
            ("x = (255, 0, 0)", "(0, 255, 128)"),
            ("x = (255, 0, 0, 0.5)", "(0, 255, 128, 0.5)"),
            ("x = (255, 0, 0, 128)", "(0, 255, 128, 128)"),
            ("x = 0xff0000", "0x00FF80"),
            ("x = 'rgba(1, 2, 3, .25)'", "rgba(0, 255, 128, 0.25)"),
            ("x = rgb(1, 2, 3)", "rgb(0, 255, 128)"),
            ("x = 'rgb(255 0 0 / 50%)'", "rgb(0 255 128 / 50%)"),
        ];
        for (src, want) in cases {
            let f = find_colors(src, "python")[0];
            assert_eq!(repaint(src, &f, (0, 255, 128)), want, "{src}");
        }
    }

    #[test]
    fn hsl_round_trip() {
        for rgb in [(30, 144, 255), (255, 0, 0), (0, 0, 0), (255, 255, 255), (128, 128, 128), (12, 200, 99)] {
            let (h, s, l) = rgb_to_hsl(rgb);
            assert_eq!(hsl_to_rgb(h, s, l), rgb);
        }
        assert_eq!(hsl_to_rgb(210.0, 1.0, 0.5), (0, 128, 255));
    }

    #[test]
    fn palette_shape() {
        let p = palette((30, 144, 255));
        assert!(p.iter().all(|(_, rgb)| *rgb != (30, 144, 255)));
        assert!(p.len() > 30);
        assert!(p[0].0.starts_with("lighter"));
        // grays have no hue: no hue rotations
        assert!(!palette((128, 128, 128)).iter().any(|(d, _)| d.starts_with("hue")));
    }

    fn texts_in(src: &str, lang: &str) -> Vec<String> {
        find_colors(src, lang).iter().map(|f| src[f.start..f.end].to_string()).collect()
    }

    #[test]
    fn javascript_and_typescript() {
        let src = r##"
class Theme {
  #add = 1;            // private field, not a color; brand is #00FF00
  primary = "#ff0000";
  css = `color: rgb(0, 128, 255); border: #123`;
  /* block comment #abcdef */
  num = 0x1E90FF;
}
"##;
        let want = vec!["#00FF00", "#ff0000", "rgb(0, 128, 255)", "#123", "#abcdef", "0x1E90FF"];
        assert_eq!(texts_in(src, "javascript"), want);
        assert_eq!(texts_in(src, "typescriptreact"), want);
    }

    #[test]
    fn rust_and_go() {
        let src = "#[derive(Debug)]\nconst RED: u32 = 0xFF0000;\nlet s = \"#00ff00\";\nfn f<'a>(x: &'a str) {}\n// see #1234\n";
        assert_eq!(texts_in(src, "rust"), vec!["0xFF0000", "#00ff00"]);
        let go = "c := \"#fff\" // fallback #000000\nraw := `#abc`\nx := (255, 0, 0)\n";
        assert_eq!(texts_in(go, "go"), vec!["#fff", "#000000", "#abc"]);
    }

    #[test]
    fn json_and_text() {
        let json = r##"{ "primary": "#1e90ff", "count": 1234, "bg": "rgba(0, 0, 0, 0.5)" }"##;
        assert_eq!(texts_in(json, "json"), vec!["#1e90ff", "rgba(0, 0, 0, 0.5)"]);
        let md = "# Title\nFixes #1234. Brand: #1e90ff, accent #f0a.\n";
        assert_eq!(texts_in(md, "markdown"), vec!["#1e90ff", "#f0a"]);
        let yaml = "primary: \"#1e90ff\"\nbg: rgb(0 0 0 / 50%)  # comment\n";
        assert_eq!(texts_in(yaml, "yaml"), vec!["#1e90ff", "rgb(0 0 0 / 50%)"]);
    }

    #[test]
    fn short_numbers_in_sentences_are_not_colors() {
        assert_eq!(texts_in(r##"a = "see #1234"; b = "#123"; c = "x #f0a""##, "javascript"), vec!["#123", "#f0a"]);
        assert_eq!(texts_in(r##"s = "color: #123; margin: 0""##, "javascript"), vec!["#123"]);
        assert_eq!(texts("a = 'fixes #123'\nb = '#1234'\n"), vec!["#1234"]);
    }

    #[test]
    fn css_values_not_selectors() {
        let css = "#add { color: #f0a; border: 1px solid #123456; }\n\
                   a:hover, #fade { background: rgb(0 0 0 / 50%) }\n\
                   /* brand #1e90ff */\n\
                   .x { &:hover { color: #FFF } }\n";
        assert_eq!(texts_in(css, "css"), vec!["#f0a", "#123456", "rgb(0 0 0 / 50%)", "#1e90ff", "#FFF"]);
        assert_eq!(texts_in(css, "scss").len(), 5);
        // CSS colors are bare: conversions stay unquoted, no code forms.
        let f = find_colors("a { color: #ff0000 }", "css")[0];
        let c: Vec<String> = conversions("a { color: #ff0000 }", &f, f.color, false).into_iter().map(|c| c.new_text).collect();
        assert_eq!(c, vec!["rgb(255, 0, 0)", "rgba(255, 0, 0, 1)"]);
        assert!(!draws_swatches("css") && draws_swatches("python"));
    }

    #[test]
    fn code_forms_follow_the_language() {
        let targets = |src: &str, lang: &str| -> Vec<String> {
            let f = find_colors(src, lang)[0];
            conversions(src, &f, f.color, false).into_iter().map(|c| c.new_text).collect()
        };
        // Python: tuple and 0x
        assert!(targets("x = '#ff0000'", "python").contains(&"(255, 0, 0)".to_string()));
        // JS: 0x but no tuple
        let js = targets("x = '#ff0000'", "javascript");
        assert!(js.contains(&"0xFF0000".to_string()) && !js.iter().any(|t| t.starts_with('(')), "{js:?}");
        // JSON and text: string forms only
        assert_eq!(targets(r##"{"x": "#ff0000"}"##, "json"), vec!["rgb(255, 0, 0)", "rgba(255, 0, 0, 1)"]);
        assert_eq!(targets("color: #ff0000", "yaml"), vec!["rgb(255, 0, 0)", "rgba(255, 0, 0, 1)"]);
    }

    #[test]
    fn presentation_includes_current_first() {
        let src = "x = '#FF0000'";
        let f = find_colors(src, "python")[0];
        let c = conversions(src, &f, f.color, true);
        assert_eq!(c[0].new_text, "#FF0000");
    }
}
