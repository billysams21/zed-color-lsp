//! zed-color-lsp: a small stdio language server that reports colors
//! (`textDocument/documentColor`) so editors draw swatches, and converts
//! them between hex / rgb() / rgba() / tuple / 0x forms through
//! `textDocument/colorPresentation` and `textDocument/codeAction`.

mod color;
mod log;
mod picker;

use std::collections::HashMap;
use std::error::Error;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use lsp_server::{Connection, ErrorCode, Message, Notification, Request, RequestId, Response};
use lsp_types::{
    ApplyWorkspaceEditParams, CodeAction, CodeActionKind, Command, ExecuteCommandOptions,
    ExecuteCommandParams, CodeActionOptions, CodeActionOrCommand, CodeActionParams,
    CodeActionProviderCapability, Color, ColorInformation, ColorPresentation,
    ColorPresentationParams, ColorProviderCapability, CompletionItem, CompletionItemKind,
    CompletionList, CompletionOptions, CompletionParams, CompletionTextEdit, Documentation, DidChangeTextDocumentParams,
    DidCloseTextDocumentParams, DidOpenTextDocumentParams, DocumentColorParams, Position,
    PositionEncodingKind, Range, ServerCapabilities, TextDocumentSyncCapability,
    TextDocumentSyncKind, TextEdit, Url, WorkspaceEdit,
};

use color::{Found, Rgba};

/// Command behind the "Pick color…" code action.
const PICK_COLOR: &str = "zed-color-lsp.pickColor";

type Docs = Arc<Mutex<HashMap<Url, Doc>>>;

struct Doc {
    text: String,
    language_id: String,
    /// When the text last changed: a completion request right after an edit
    /// is as-you-type, not Ctrl+Space (Zed sends both the same way).
    changed_at: Instant,
}

/// Completion requests this soon after an edit are treated as typing.
const TYPING_WINDOW: Duration = Duration::from_millis(400);

/// Byte offset <-> LSP position (UTF-16 columns).
struct LineIndex<'a> {
    text: &'a str,
    starts: Vec<usize>,
}

impl<'a> LineIndex<'a> {
    fn new(text: &'a str) -> Self {
        let mut starts = vec![0];
        starts.extend(text.match_indices('\n').map(|(i, _)| i + 1));
        Self { text, starts }
    }

    fn position(&self, offset: usize) -> Position {
        let line = self.starts.partition_point(|&s| s <= offset) - 1;
        let col = self.text[self.starts[line]..offset].encode_utf16().count();
        Position::new(line as u32, col as u32)
    }

    fn offset(&self, pos: Position) -> usize {
        let Some(&start) = self.starts.get(pos.line as usize) else {
            return self.text.len();
        };
        let mut units = 0u32;
        for (i, ch) in self.text[start..].char_indices() {
            if units >= pos.character || ch == '\n' {
                return start + i;
            }
            units += ch.len_utf16() as u32;
        }
        self.text.len()
    }

    fn range(&self, start: usize, end: usize) -> Range {
        Range::new(self.position(start), self.position(end))
    }
}

fn to_lsp_color(c: Rgba) -> Color {
    Color {
        red: c.r as f32 / 255.0,
        green: c.g as f32 / 255.0,
        blue: c.b as f32 / 255.0,
        alpha: c.a,
    }
}

fn from_lsp_color(c: Color) -> Rgba {
    let ch = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    Rgba { r: ch(c.red), g: ch(c.green), b: ch(c.blue), a: c.alpha.clamp(0.0, 1.0) }
}

fn main() -> Result<(), Box<dyn Error + Sync + Send>> {
    if std::env::args().any(|a| a == "--version") {
        println!("zed-color-lsp {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }

    let (conn, io_threads) = Connection::stdio();
    let caps = ServerCapabilities {
        position_encoding: Some(PositionEncodingKind::UTF16),
        text_document_sync: Some(TextDocumentSyncCapability::Kind(TextDocumentSyncKind::FULL)),
        color_provider: Some(ColorProviderCapability::Simple(true)),
        code_action_provider: Some(CodeActionProviderCapability::Options(CodeActionOptions {
            code_action_kinds: Some(vec![CodeActionKind::REFACTOR_REWRITE]),
            resolve_provider: Some(false),
            work_done_progress_options: Default::default(),
        })),
        completion_provider: Some(CompletionOptions {
            resolve_provider: Some(false),
            ..Default::default()
        }),
        execute_command_provider: picker::AVAILABLE.then(|| ExecuteCommandOptions {
            commands: vec![PICK_COLOR.to_string()],
            work_done_progress_options: Default::default(),
        }),
        ..Default::default()
    };
    let (init_id, _init_params) = conn.initialize_start()?;
    conn.initialize_finish(
        init_id,
        serde_json::json!({
            "capabilities": caps,
            "serverInfo": { "name": "zed-color-lsp", "version": env!("CARGO_PKG_VERSION") },
        }),
    )?;

    let docs: Docs = Arc::new(Mutex::new(HashMap::new()));
    for msg in &conn.receiver {
        match msg {
            Message::Request(req) => {
                if conn.handle_shutdown(&req)? {
                    break;
                }
                let summary = log::request_summary(&req);
                let resp = if req.method == "workspace/executeCommand" {
                    execute_command(&docs, &conn.sender, req)
                } else {
                    handle_request(&docs.lock().unwrap(), req)
                };
                log::line(&format!("{summary} -> {}", log::response_summary(&resp)));
                conn.sender.send(Message::Response(resp))?;
            }
            Message::Notification(n) => {
                log::line(&n.method);
                handle_notification(&mut docs.lock().unwrap(), n)
            }
            Message::Response(_) => {}
        }
    }
    drop(conn); // close the writer channel so the IO threads can finish
    io_threads.join()?;
    Ok(())
}

fn handle_notification(docs: &mut HashMap<Url, Doc>, n: Notification) {
    match n.method.as_str() {
        "textDocument/didOpen" => {
            if let Ok(p) = serde_json::from_value::<DidOpenTextDocumentParams>(n.params) {
                docs.insert(
                    p.text_document.uri,
                    Doc {
                        text: p.text_document.text,
                        language_id: p.text_document.language_id,
                        changed_at: Instant::now() - TYPING_WINDOW,
                    },
                );
            }
        }
        "textDocument/didChange" => {
            if let Ok(p) = serde_json::from_value::<DidChangeTextDocumentParams>(n.params) {
                // Full sync: the last change carries the whole document.
                if let (Some(doc), Some(change)) =
                    (docs.get_mut(&p.text_document.uri), p.content_changes.into_iter().last())
                {
                    doc.text = change.text;
                    doc.changed_at = Instant::now();
                }
            }
        }
        "textDocument/didClose" => {
            if let Ok(p) = serde_json::from_value::<DidCloseTextDocumentParams>(n.params) {
                docs.remove(&p.text_document.uri);
            }
        }
        _ => {}
    }
}

fn handle_request(docs: &HashMap<Url, Doc>, req: Request) -> Response {
    let id = req.id.clone();
    let result = match req.method.as_str() {
        "textDocument/documentColor" => serde_json::from_value::<DocumentColorParams>(req.params)
            .map(|p| serde_json::to_value(document_colors(docs.get(&p.text_document.uri))).unwrap()),
        "textDocument/colorPresentation" => {
            serde_json::from_value::<ColorPresentationParams>(req.params).map(|p| {
                serde_json::to_value(color_presentations(docs.get(&p.text_document.uri), &p)).unwrap()
            })
        }
        "textDocument/completion" => serde_json::from_value::<CompletionParams>(req.params).map(|p| {
            let uri = &p.text_document_position.text_document.uri;
            serde_json::to_value(palette_completions(docs.get(uri), uri, p.text_document_position.position)).unwrap()
        }),
        "textDocument/codeAction" => serde_json::from_value::<CodeActionParams>(req.params)
            .map(|p| serde_json::to_value(code_actions(docs.get(&p.text_document.uri), &p)).unwrap()),
        _ => {
            return Response::new_err(id, ErrorCode::MethodNotFound as i32, format!("unhandled: {}", req.method))
        }
    };
    match result {
        Ok(v) => Response::new_ok(id, v),
        Err(e) => Response::new_err(id, ErrorCode::InvalidParams as i32, e.to_string()),
    }
}

fn document_colors(doc: Option<&Doc>) -> Vec<ColorInformation> {
    let Some(doc) = doc else { return Vec::new() };
    if !color::draws_swatches(&doc.language_id) {
        return Vec::new(); // e.g. CSS: Zed's CSS server already draws them
    }
    let index = LineIndex::new(&doc.text);
    color::find_colors(&doc.text, &doc.language_id)
        .into_iter()
        .map(|f| ColorInformation { range: index.range(f.start, f.end), color: to_lsp_color(f.color) })
        .collect()
}

fn color_presentations(doc: Option<&Doc>, p: &ColorPresentationParams) -> Vec<ColorPresentation> {
    let Some(doc) = doc else { return Vec::new() };
    let index = LineIndex::new(&doc.text);
    let (start, end) = (index.offset(p.range.start), index.offset(p.range.end));
    let picked = from_lsp_color(p.color);
    // Reuse what we know about the color at that range (its format and
    // whether it sits in a string or in code); otherwise treat it as text.
    let found = color::find_colors(&doc.text, &doc.language_id)
        .into_iter()
        .find(|f| f.start == start && f.end == end)
        .unwrap_or(Found {
            start,
            end,
            color: picked,
            format: color::Format::Hex,
            context: color::Context::Text,
            upper: false,
            tuple_ok: false,
            hex_int_ok: false,
        });
    color::conversions(&doc.text, &found, picked, true)
        .into_iter()
        .map(|c| ColorPresentation {
            label: c.label,
            text_edit: Some(TextEdit::new(index.range(c.start, c.end), c.new_text)),
            additional_text_edits: None,
        })
        .collect()
}

fn code_actions(doc: Option<&Doc>, p: &CodeActionParams) -> Vec<CodeActionOrCommand> {
    let Some(doc) = doc else { return Vec::new() };
    if let Some(only) = &p.context.only {
        let ours = "refactor.rewrite";
        if !only.iter().any(|k| ours.starts_with(k.as_str())) {
            return Vec::new();
        }
    }
    let index = LineIndex::new(&doc.text);
    let (rs, re) = (index.offset(p.range.start), index.offset(p.range.end));
    let mut actions = Vec::new();
    for found in color::find_colors(&doc.text, &doc.language_id) {
        let (s, e) = found.action_span();
        if !(s <= re && rs <= e) {
            continue;
        }
        if picker::AVAILABLE {
            let range = index.range(found.start, found.end);
            actions.push(CodeActionOrCommand::CodeAction(CodeAction {
                title: "Pick color\u{2026}".to_string(),
                kind: Some(CodeActionKind::REFACTOR_REWRITE),
                command: Some(pick_command(&p.text_document.uri, range, &doc.text[found.start..found.end])),
                ..Default::default()
            }));
        }
        for c in color::conversions(&doc.text, &found, found.color, false) {
            let edit = TextEdit::new(index.range(c.start, c.end), c.new_text);
            actions.push(CodeActionOrCommand::CodeAction(CodeAction {
                title: format!("Convert color to {}", c.label),
                kind: Some(CodeActionKind::REFACTOR_REWRITE),
                edit: Some(WorkspaceEdit {
                    changes: Some(HashMap::from([(p.text_document.uri.clone(), vec![edit])])),
                    ..Default::default()
                }),
                ..Default::default()
            }));
        }
    }
    actions
}

/// The PICK_COLOR command for the color at `range` whose text is `text`.
fn pick_command(uri: &Url, range: Range, text: &str) -> Command {
    let args = serde_json::json!({ "uri": uri, "range": range, "text": text });
    Command::new("Pick color".into(), PICK_COLOR.into(), Some(vec![args]))
}

static PICKER_OPEN: AtomicBool = AtomicBool::new(false);
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

/// The color in `doc` that a pick was started on: same range and text if the
/// document hasn't moved, else the same text nearest to where it was.
fn locate(doc: &Doc, range: Range, text: &str) -> Option<Found> {
    let index = LineIndex::new(&doc.text);
    let (start, end) = (index.offset(range.start), index.offset(range.end));
    color::find_colors(&doc.text, &doc.language_id)
        .into_iter()
        .filter(|f| &doc.text[f.start..f.end] == text)
        .min_by_key(|f| (f.start != start || f.end != end, f.start.abs_diff(start)))
}

/// `workspace/executeCommand` for PICK_COLOR: answer at once, open the dialog
/// on its own thread, then send the edit back with `workspace/applyEdit`.
fn execute_command(docs: &Docs, sender: &crossbeam_channel::Sender<Message>, req: Request) -> Response {
    let id = req.id.clone();
    let parsed = serde_json::from_value::<ExecuteCommandParams>(req.params)
        .ok()
        .filter(|p| p.command == PICK_COLOR)
        .and_then(|p| p.arguments.into_iter().next())
        .and_then(|a| {
            let uri: Url = serde_json::from_value(a.get("uri")?.clone()).ok()?;
            let range: Range = serde_json::from_value(a.get("range")?.clone()).ok()?;
            let text = a.get("text")?.as_str()?.to_string();
            Some((uri, range, text))
        });
    let Some((uri, range, text)) = parsed else {
        return Response::new_err(id, ErrorCode::InvalidParams as i32, "bad pickColor arguments".into());
    };
    let found = docs.lock().unwrap().get(&uri).and_then(|d| locate(d, range, &text));
    let Some(found) = found else { return Response::new_ok(id, serde_json::Value::Null) };
    if PICKER_OPEN.swap(true, Ordering::SeqCst) {
        return Response::new_ok(id, serde_json::Value::Null); // one dialog at a time
    }

    let (docs, sender) = (docs.clone(), sender.clone());
    std::thread::spawn(move || {
        let c = found.color;
        let picked = picker::pick((c.r, c.g, c.b), &format!("Pick color \u{2014} {text}"));
        PICKER_OPEN.store(false, Ordering::SeqCst);
        let Some(rgb) = picked else { return };
        let edit = {
            let docs = docs.lock().unwrap();
            let Some(doc) = docs.get(&uri) else { return };
            let Some(f) = locate(doc, range, &text) else { return };
            let new_text = color::repaint(&doc.text, &f, rgb);
            TextEdit::new(LineIndex::new(&doc.text).range(f.start, f.end), new_text)
        };
        let params = ApplyWorkspaceEditParams {
            label: Some("Pick color".into()),
            edit: WorkspaceEdit { changes: Some(HashMap::from([(uri, vec![edit])])), ..Default::default() },
        };
        let id = RequestId::from(format!("pick-{}", NEXT_ID.fetch_add(1, Ordering::SeqCst)));
        let _ = sender.send(Message::Request(Request::new(id, "workspace/applyEdit".into(), params)));
    });
    Response::new_ok(id, serde_json::Value::Null)
}

/// Ctrl+Space on a color: Zed's completion menu becomes a palette (Zed draws
/// a swatch for items of kind Color). Every item replaces the color in its
/// own format. Zed matches the typed word against the item's display text
/// (label + detail), so the detail ends with the original color and
/// `filterText` points at it: the items survive with the cursor mid-color.
fn palette_completions(doc: Option<&Doc>, uri: &Url, pos: Position) -> CompletionList {
    let empty = CompletionList { is_incomplete: true, items: Vec::new() };
    let Some(doc) = doc else { return empty };
    if doc.changed_at.elapsed() < TYPING_WINDOW {
        return empty;
    }
    let index = LineIndex::new(&doc.text);
    let off = index.offset(pos);
    let Some(found) = color_near(doc, off) else { return empty };
    let orig = &doc.text[found.start..found.end];
    // Clicking the swatch puts the cursor just before the color (Zed draws
    // the swatch there), e.g. on the opening quote. Then the edit starts at
    // the cursor and writes the characters in between back unchanged.
    let (lo, hi) = (off.min(found.start), off.max(found.end));
    let (before, after) = (&doc.text[lo..found.start], &doc.text[found.end..hi]);
    let range = index.range(lo, hi);
    let c = found.color;
    let mut items: Vec<CompletionItem> = Vec::new();
    if picker::AVAILABLE {
        // First row: open the color dialog for an exact color. Its edit
        // leaves the text as it is; Zed then runs the attached command.
        items.push(CompletionItem {
            label: "Pick exact color\u{2026}".to_string(),
            kind: Some(CompletionItemKind::COLOR),
            detail: Some(format!("color dialog \u{00b7} {orig}")),
            sort_text: Some("0000".to_string()),
            filter_text: Some(orig.to_string()),
            text_edit: Some(CompletionTextEdit::Edit(TextEdit::new(
                range,
                doc.text[lo..hi].to_string(),
            ))),
            command: Some(pick_command(uri, index.range(found.start, found.end), orig)),
            ..Default::default()
        });
    }
    items.extend(color::palette((c.r, c.g, c.b))
        .into_iter()
        .enumerate()
        .map(|(i, (desc, rgb))| {
            let new_text = color::repaint(&doc.text, &found, rgb);
            CompletionItem {
                label: new_text.clone(),
                kind: Some(CompletionItemKind::COLOR),
                detail: Some(format!("{desc} \u{00b7} {orig}")),
                // Zed reads the swatch from the label when it is a plain
                // #rgb/#rrggbb or comma rgb()/rgba(); otherwise from here.
                documentation: (!zed_parses_label(&new_text)).then(|| {
                    Documentation::String(format!("#{:02x}{:02x}{:02x}", rgb.0, rgb.1, rgb.2))
                }),
                sort_text: Some(format!("{:04}", i + 1)),
                filter_text: Some(orig.to_string()),
                text_edit: Some(CompletionTextEdit::Edit(TextEdit::new(
                    range,
                    format!("{before}{new_text}{after}"),
                ))),
                ..Default::default()
            }
        }));
    CompletionList { is_incomplete: false, items }
}

/// Whether Zed's completion color extractor understands `label` by itself.
fn zed_parses_label(label: &str) -> bool {
    (label.starts_with('#') && matches!(label.len(), 4 | 7))
        || (label.starts_with("rgb") && !label.contains('/') && !label.ends_with(", 0)"))
}

/// The color the cursor is on, or just before: inside its text, on the
/// quotes of a string that holds only the color, or one character before it
/// on the same line (where clicking the swatch leaves the cursor).
fn color_near(doc: &Doc, off: usize) -> Option<Found> {
    let colors = color::find_colors(&doc.text, &doc.language_id);
    let on = |f: &&Found| f.start <= off && off <= f.end;
    let near = |f: &&Found| {
        let (s, e) = f.action_span();
        (s <= off && off <= e)
            || (off + 1 == f.start && doc.text.as_bytes().get(off).is_some_and(|&b| b != b'\n'))
    };
    colors.iter().find(on).or_else(|| colors.iter().find(near)).copied()
}
