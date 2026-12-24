# Releasing Twinkle Lite

Checklist for cutting a public Windows x64 release on
`https://github.com/Rofii/Twinkle-Lite`.

## 1. Pre-release checks

1. Update `version = "X.Y.Z"` in `Cargo.toml` (single source of truth for the
   binary PE `VS_VERSION_INFO`, manifest version, `--Version`, installer
   metadata, `--Help`, and package manifests).
2. Run `cargo check` once without `--locked`. `Cargo.lock` also records the
   version, so `--locked` commands fail until it is updated. Commit both files.
3. Run build, unit tests, and the local packaging script:
   ```powershell
   cargo check --locked
   cargo test --locked
   .\scripts\package-release.ps1 -ExpectedVersion X.Y.Z
   ```
4. With monitors awake, run the end-to-end hardware smoke test:
   ```powershell
   .\scripts\smoke-test.ps1
   ```
5. Verify `dist/` contains:
   - `TwinkleLite-Setup-X.Y.Z-x64.exe`
   - `TwinkleLite-Portable-X.Y.Z-x64.zip`
   - `SHA256SUMS.txt`
   - Rendered `winget/` and `scoop/` manifests.

## 2. Tag and push

Commit the version bump (`Cargo.toml` and `Cargo.lock`) and push an annotated or lightweight `vX.Y.Z` tag:

```powershell
git tag vX.Y.Z
git push origin main
git push origin vX.Y.Z
```

Pushing `vX.Y.Z` triggers `.github/workflows/release.yml`, which:
- Verifies the tag matches `Cargo.toml`.
- Runs `cargo test --locked` and `cargo build --release --locked` with
  `RUSTFLAGS="-D warnings"`.
- Runs `scripts/package-release.ps1` on `windows-latest`.
- Uploads the rendered `winget/` and `scoop/` manifests as the workflow
  artifact `package-manifests-vX.Y.Z`.
- Creates a **Draft GitHub Release** attaching the installer `.exe`, portable
  `.zip`, and `SHA256SUMS.txt`.

To rebuild the draft for a tag that is already pushed, run the workflow manually
and enter the tag. It checks out that tag, whichever branch is selected.
Actions are pinned to commit SHAs; update the SHA and its version comment
together.

## 3. Review and publish

1. Open **Releases** on GitHub and review the generated draft notes and
   checksums.
2. Download and test `TwinkleLite-Setup-X.Y.Z-x64.exe` once if desired.
3. Click **Publish release**.

## 4. Optional: submit to WinGet & Scoop

After the GitHub Release is published (so its download URLs are live):

- **WinGet**: download `package-manifests-vX.Y.Z` from the GitHub Actions run
  (or use local `dist/winget/`), validate with `winget validate <dir>`, and open
  a PR to `microsoft/winget-pkgs` under
  `manifests/r/Rofii/TwinkleLite/X.Y.Z/` (or use `wingetcreate`).
- **Scoop**: copy `dist/scoop/twinkle-lite.json` into your Scoop bucket
  (`bucket/twinkle-lite.json`). Subsequent releases can auto-update via Scoop's
  `checkver` + `autoupdate` using `SHA256SUMS.txt`.

## Future code signing

Releases are currently unsigned. When ready to eliminate SmartScreen warnings
for new releases, either apply for free open-source signing via
[SignPath.io](https://signpath.io/) or configure Azure Trusted Signing and sign
both `target/release/twinkle-lite.exe` (before Inno Setup compilation) and the
resulting `TwinkleLite-Setup-X.Y.Z-x64.exe` before computing `SHA256SUMS.txt`.
