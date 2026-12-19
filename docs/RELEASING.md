# Releasing

Maintainer notes.

1. Bump `version` in `extension.toml`, `Cargo.toml` and `server/Cargo.toml`
   (all three must match), then run `cargo build` in the root and in `server/`
   so both `Cargo.lock` files pick up the new version, and commit.
2. Optional dry run: Actions → Release → Run workflow builds all 6 platforms
   without publishing anything.
3. Tag and push: `git tag v0.2.0` and `git push origin v0.2.0`.
4. [`.github/workflows/release.yml`](../.github/workflows/release.yml) checks that the
   tag matches the three versions, builds the server for 6 platforms and
   publishes a GitHub Release with `zed-color-lsp-<os>-<arch>.<zip|tar.gz>`.
   Installed extensions pick up the new server on their next start.
5. To publish to (or update in) Zed's extension registry: open a PR against
   [zed-industries/extensions](https://github.com/zed-industries/extensions)
   that adds or moves the `extensions/color-picker-lsp` submodule to the tagged commit,
   with the same `version` in its `extensions.toml`. See Zed's
   [publishing guide](https://zed.dev/docs/extensions/publishing/publishing-guide).

[`ci.yml`](../.github/workflows/ci.yml) runs the unit and stdio tests on Windows,
macOS and Linux, and builds the extension to WebAssembly, on every push.
