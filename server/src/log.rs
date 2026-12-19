//! Opt-in debug log. Writes one line per message to `zed-color-lsp.log` next
//! to the executable, but only if that file already exists, so turning it on
//! is `New-Item ~\.cargo\bin\zed-color-lsp.log` and off is deleting it.

use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;
use std::sync::OnceLock;

use lsp_server::{Request, Response};

fn path() -> Option<&'static PathBuf> {
    static PATH: OnceLock<Option<PathBuf>> = OnceLock::new();
    PATH.get_or_init(|| {
        let p = std::env::current_exe().ok()?.with_file_name("zed-color-lsp.log");
        p.is_file().then_some(p)
    })
    .as_ref()
}

pub fn line(msg: &str) {
    let Some(p) = path() else { return };
    if let Ok(mut f) = OpenOptions::new().append(true).open(p) {
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() % 100_000_000)
            .unwrap_or(0);
        let _ = writeln!(f, "{t:>8} {msg}");
    }
}

/// Method plus the request's position/range, if any.
pub fn request_summary(req: &Request) -> String {
    let p = &req.params;
    let at = p
        .get("position")
        .or_else(|| p.get("range").and_then(|r| r.get("start")))
        .map(|pos| format!(" @{}:{}", pos["line"], pos["character"]))
        .unwrap_or_default();
    let ctx = p.get("context").map(|c| format!(" ctx={c}")).unwrap_or_default();
    format!("{}{at}{ctx}", req.method)
}

/// "N items" for lists, else a short form of the result or error.
pub fn response_summary(resp: &Response) -> String {
    if let Some(e) = &resp.error {
        return format!("error {}", e.message);
    }
    match &resp.result {
        Some(serde_json::Value::Array(a)) => format!("{} items", a.len()),
        Some(v) if v.get("items").is_some() => format!(
            "{} items (incomplete={})",
            v["items"].as_array().map_or(0, |a| a.len()),
            v["isIncomplete"]
        ),
        Some(v) => v.to_string().chars().take(80).collect(),
        None => "null".into(),
    }
}
