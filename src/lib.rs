//! Zed extension that starts `zed-color-lsp` for Python, next to the
//! default Python language servers.
//!
//! The binary is found, in order, at:
//!   1. `lsp.color-lsp.binary.path` in Zed settings (with optional `arguments`/`env`),
//!   2. `zed-color-lsp` on the worktree's PATH (e.g. `~/.cargo/bin` after
//!      `cargo install --path server`).

use zed_extension_api::{self as zed, settings::LspSettings, LanguageServerId, Result};

const SERVER_ID: &str = "color-lsp";
const BINARY: &str = "zed-color-lsp";

struct ColorLspExtension;

impl zed::Extension for ColorLspExtension {
    fn new() -> Self {
        ColorLspExtension
    }

    fn language_server_command(
        &mut self,
        _language_server_id: &LanguageServerId,
        worktree: &zed::Worktree,
    ) -> Result<zed::Command> {
        let binary = LspSettings::for_worktree(SERVER_ID, worktree)
            .ok()
            .and_then(|s| s.binary);
        let args = binary.as_ref().and_then(|b| b.arguments.clone()).unwrap_or_default();
        let env = binary
            .as_ref()
            .and_then(|b| b.env.clone())
            .map(|e| e.into_iter().collect())
            .unwrap_or_default();

        let command = binary
            .and_then(|b| b.path)
            .or_else(|| worktree.which(BINARY))
            .ok_or_else(|| {
                format!(
                    "{BINARY} not found. Install it with `cargo install --path server` from the \
                     zed-color-lsp project, or set `lsp.{SERVER_ID}.binary.path` in Zed settings."
                )
            })?;

        Ok(zed::Command { command, args, env })
    }
}

zed::register_extension!(ColorLspExtension);
