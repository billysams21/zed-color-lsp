//! Zed extension that starts `zed-color-lsp` for Python, next to the
//! default Python language servers.
//!
//! The binary is found, in order, at:
//!   1. `lsp.color-picker-lsp.binary.path` in Zed settings (with optional `arguments`/`env`),
//!   2. `zed-color-lsp` on the worktree's PATH (e.g. `~/.cargo/bin` after
//!      `cargo install --path server`, handy while developing),
//!   3. otherwise it is downloaded from the latest GitHub release of
//!      billysams21/zed-color-lsp into the extension's work directory.

use std::fs;

use zed_extension_api::{
    self as zed, settings::LspSettings, LanguageServerId, LanguageServerInstallationStatus, Result,
};

const SERVER_ID: &str = "color-picker-lsp";
const BINARY: &str = "zed-color-lsp";
const REPO: &str = "billysams21/zed-color-lsp";

#[derive(Default)]
struct ColorLspExtension {
    /// Path of the downloaded binary, once found or installed this session.
    downloaded: Option<String>,
}

impl ColorLspExtension {
    /// The server binary from the latest GitHub release, downloading it on
    /// first use and when a new release appears. Older versions are removed.
    fn downloaded_binary(&mut self, id: &LanguageServerId) -> Result<String> {
        if let Some(path) = &self.downloaded {
            if fs::metadata(path).is_ok_and(|m| m.is_file()) {
                return Ok(path.clone());
            }
        }

        zed::set_language_server_installation_status(
            id,
            &LanguageServerInstallationStatus::CheckingForUpdate,
        );
        let release = zed::latest_github_release(
            REPO,
            zed::GithubReleaseOptions { require_assets: true, pre_release: false },
        )?;

        let (os, arch) = zed::current_platform();
        let os = match os {
            zed::Os::Mac => "macos",
            zed::Os::Linux => "linux",
            zed::Os::Windows => "windows",
        };
        let arch = match arch {
            zed::Architecture::Aarch64 => "aarch64",
            zed::Architecture::X8664 => "x86_64",
            zed::Architecture::X86 => return Err("zed-color-lsp has no 32-bit x86 build".into()),
        };
        let (ext, file_type, exe) = if os == "windows" {
            ("zip", zed::DownloadedFileType::Zip, ".exe")
        } else {
            ("tar.gz", zed::DownloadedFileType::GzipTar, "")
        };
        let asset_name = format!("{BINARY}-{os}-{arch}.{ext}");
        let asset = release
            .assets
            .iter()
            .find(|a| a.name == asset_name)
            .ok_or_else(|| format!("release {} has no asset {asset_name}", release.version))?;

        let version_dir = format!("{BINARY}-{}", release.version);
        let binary_path = format!("{version_dir}/{BINARY}{exe}");
        if !fs::metadata(&binary_path).is_ok_and(|m| m.is_file()) {
            zed::set_language_server_installation_status(
                id,
                &LanguageServerInstallationStatus::Downloading,
            );
            zed::download_file(&asset.download_url, &version_dir, file_type)
                .map_err(|e| format!("downloading {asset_name}: {e}"))?;
            zed::make_file_executable(&binary_path)?;

            // Keep only the version just installed.
            if let Ok(entries) = fs::read_dir(".") {
                for entry in entries.flatten() {
                    let name = entry.file_name().to_string_lossy().to_string();
                    if name.starts_with(&format!("{BINARY}-")) && name != version_dir {
                        fs::remove_dir_all(entry.path()).ok();
                    }
                }
            }
        }
        zed::set_language_server_installation_status(id, &LanguageServerInstallationStatus::None);

        self.downloaded = Some(binary_path.clone());
        Ok(binary_path)
    }
}

impl zed::Extension for ColorLspExtension {
    fn new() -> Self {
        Self::default()
    }

    fn language_server_command(
        &mut self,
        language_server_id: &LanguageServerId,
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

        let command = match binary.and_then(|b| b.path).or_else(|| worktree.which(BINARY)) {
            Some(path) => path,
            None => self.downloaded_binary(language_server_id)?,
        };

        Ok(zed::Command { command, args, env })
    }
}

zed::register_extension!(ColorLspExtension);
