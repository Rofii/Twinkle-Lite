# Resolution of High Priority Audit Findings

- **Date:** 2026-12-22
- **Source audits:** `.audits/twinkle-lite-audit-2026-12-22/audit-gemini-neon-high.md` and `review-buffy-high.md`
- **Author:** Buffy (Freebuff) — High thinking

This file records the high priority fixes applied to Twinkle Lite. Scope: audit
findings C-1, C-2, C-3, C-4 (audit P0) and C-18 (flagged in the review as the
highest real-world risk). Medium and low findings not listed here were left
unchanged.

## Fixes applied

### C-1: `&mut App` re-entrancy in window procedures

- `src/app.rs` `show_tray_menu`: `SetForegroundWindow` is now wrapped in `with_modal`.
- `src/app.rs` `open_flyout`: `SetForegroundWindow` and `InvalidateRect` for an
  already open flyout are now wrapped in `with_modal`.
- `src/settings_ui.rs` `present_settings`: `ShowWindow`, `SetWindowPos` (both
  calls) and `SetForegroundWindow` are now wrapped in `with_modal`.
- `src/settings_ui.rs` `hotkey_wndproc` `WM_LBUTTONDOWN`: `SetFocus` is now
  wrapped in `with_modal`.
- `src/flyout.rs` `on_data_changed`: `ReleaseCapture` is now wrapped in
  `with_modal`.
- `src/overlay.rs` `show`: the first `CreateWindowExW` and the
  `ShowWindow`/`SetTimer`/`InvalidateRect` block are wrapped in `with_modal`.
- `src/flyout.rs` `flyout_wndproc` and `src/overlay.rs` `overlay_wndproc`:
  `WM_NCDESTROY` is now handled before the `modal_active()` check. This keeps
  state cleanup and font release working when a window is destroyed during a
  modal loop.
- `AGENTS.md`: the `with_modal` invariant now lists the synchronous Win32 calls
  that must be guarded and the `WM_NCDESTROY` ordering rule.

The `RefCell<App>` refactor suggested by the audit was not used. The guarded
calls and ordering fix address the concrete defects without changing the app
structure or memory budget.

### C-2: Interactive console output for the GUI-subsystem binary

- `src/cli.rs`: added `ensure_console_output()`. When both stdout and stderr
  handles are invalid (no redirected output), it calls
  `AttachConsole(ATTACH_PARENT_PROCESS)`. Each print helper calls it before
  writing.
- `Cargo.toml`: added the `Win32_System_Console` feature to `windows-sys`.
- `README.md`: added a note that interactive PowerShell may return before the
  command finishes, and that piping (`| Out-String`) waits for output and sets
  `$LASTEXITCODE`.
- A separate `.com` wrapper was not added. PowerShell's asynchronous return for
  GUI-subsystem programs remains; the README documents the pipe workaround.

### C-3: `ScanFinished` overwrote saved brightness

- `src/app.rs` `Event::ScanFinished`: a saved brightness value is now written
  only when the display entry has no brightness yet (first-time discovery).
  Existing saved values are kept.
- `schedule_save()` now runs only when a value was actually added. Startup scans
  with existing saved values no longer rewrite `settings.ini` every time.
- Explicit user, CLI and hotkey brightness changes still save through
  `Event::OpDone`, so saved values keep updating on real changes.

### C-4: `WM_COPYDATA` IPC path check and argument framing

- `src/cli.rs` `forward_to_running`: arguments are now joined with NUL (`\0`)
  instead of newline, so empty arguments and newline characters in arguments
  cannot inject or drop flags.
- `src/app.rs`:
  - Decodes the payload without stopping at an interior NUL, removing only the
    single terminating NUL added by `wide`. Trailing empty arguments are kept.
  - Arguments are split on `\0` with no empty-part filter. An empty argument
    list stays empty.
  - `valid_reply_path()` now rejects any reply path whose parent is not the
    temp folder or whose file name is not `twinkle-lite-*.reply`. Invalid IPC
    messages are ignored (return 0).
- `AGENTS.md`: IPC description updated to NUL-separated arguments and the
  reply path rule.

### C-18: Smoke test could change brightness and skip restore

- `scripts/smoke-test.ps1`:
  - Initializes `$script:savedBrightness = $null` explicitly.
  - Steps `--Set`, readback and `--Offset` throw if no starting brightness was
    read, so a failed Step 2 can no longer trigger `$null -le 50` and set a
    monitor to 55.
  - Restoration runs only when a starting brightness exists; otherwise the
    script prints `SKIP: restore brightness (starting value was not read)`.
  - The Step 3 label now matches its actual check.
  - The `finally` block waits up to 3 seconds for the host window to close
    after `--Quit`.

## Checks run

- `cargo check`: pass, 0 warnings.
- `cargo test`: pass, 16/16 tests.
- `cargo build --release`: pass, 0 warnings.

Not run: `scripts/smoke-test.ps1`, live hardware/DDC checks, and manual UI
checks. Monitors were not touched, and the app was not started. The review's
PowerShell `$null -le 50` behavior was confirmed during the review.

— Buffy (Freebuff), High thinking
