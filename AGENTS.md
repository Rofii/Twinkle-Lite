# AGENTS.md — Twinkle Lite repository guide

Working guide for coding agents. Read `README.md` for user-facing behavior,
CLI flags, default INI config, and verified test results.

## Project summary

Twinkle Lite is a low-memory Windows 10/11 x64 tray app for DDC/CI monitor
brightness, contrast, and manual desktop-wide night mode warmth. It is a single
Rust 2021 process using raw `windows-sys` calls (no web view, GUI toolkit,
installer, network calls, or telemetry). The design goal is minimal idle memory
and CPU: one hidden host window, one blocking DDC worker thread, on-demand
`Magnification.dll` loading, and on-demand UI windows destroyed on close.

## Build and checks

Run from the repository root:

```powershell
cargo check
cargo test
cargo build --release
```

Expected baseline: 0 warnings and all unit tests passing (pure tests; they do
not touch hardware, the desktop color matrix, or user settings).

For UI, CLI, hotkey, autostart, or DDC changes, run the smoke test with
monitors awake:

```powershell
.\scripts\smoke-test.ps1
```

For memory measurements:

```powershell
.\scripts\measure-memory.ps1 -ProcessName "twinkle-lite" -Label "Twinkle Lite idle" -Seconds 30
```

Scripts use Windows PowerShell (`powershell.exe`). From Git Bash, invoke with
`powershell.exe -NoProfile -ExecutionPolicy Bypass -File <script>`. Native
Windows tools with `/` switches may need `MSYS2_ARG_CONV_EXCL='*'`.

## Non-negotiable invariants

- **Raw Win32 only**: use `windows-sys` directly with explicit types/casts; do
  not add a GUI toolkit or wrapper crate. Add only needed `windows-sys`
  features in `Cargo.toml`. Keep the release profile small (`opt-level = "s"`,
  LTO, `panic = "abort"`, stripped).
- **Single-process, event-driven**: do not add polling timers, extra background
  threads, persistent hidden UI windows, or runtime services. `FlyoutState`,
  `SettingsState`, and `OverlayState` stay `Option`s on `App` (created on
  demand, destroyed on close).
- **Non-blocking UI thread**: never call DDC/CI functions (`GetMonitorBrightness`,
  `SetMonitorBrightness`, `SetMonitorContrast`, `SetVCPFeature`, etc.) on the
  UI thread; route all hardware work through `ddc-worker` and post
  `WM_WORKER_EVENT`.
- **Re-entrancy safety**: wrap native popup menus, message boxes, and
  synchronous Win32 calls that can dispatch messages back into our window procs
  with `with_modal` / `modal_active`. Handle `WM_NCDESTROY` before checking
  `modal_active()`.
- **Dynamic `Magnification.dll`**: keep it loaded via `LoadLibraryW` /
  `GetProcAddress` on demand and released with `MagUninitialize` + `FreeLibrary`
  when night mode is off or loses ownership (never statically link into the IAT).
- **Resource & config hygiene**: clean up all Win32/GDI handles, hotkeys, tray
  icon, night mode, and worker thread on every exit path. Use
  `app.schedule_save()` for debounced writes and `app.save_config_now()` on
  close/exit — never write config on every slider tick. Preserve backward-compatible,
  tolerant INI parsing.
- **Zero warnings**: remove dead code instead of adding `#[allow(dead_code)]`.

## Hardware & PC safety rules

This workspace is on the user's real Windows PC with three LG UltraGear DDC/CI
monitors. Before running hardware, UI, hotkey, night-mode, or autostart tests,
read `docs/hardware-testing.md`. Always save and restore monitor
brightness/contrast, back up and restore `%APPDATA%\Twinkle Lite\settings.ini`,
leave no stray `TwinkleLite` Run registry value, leave the desktop color matrix
at identity, never stop or modify the installed original Twinkle Tray, and
clean up any temp test helpers or app instances you started.

## Detailed reference docs

Read only the doc(s) relevant to your task:

- `docs/architecture.md` — runtime identifiers, window classes, timers, hotkey
  IDs, `main.rs`/`app.rs` lifecycle, `worker.rs`/`monitor.rs` DDC design,
  `cli.rs` IPC protocol, and `config.rs` INI/hotkey/autostart rules.
- `docs/night-mode.md` — `night_mode.rs` state machine, `KELVIN_GAIN_TABLE` &
  baseline matrix invariants, ownership verification, conflict/restore handling,
  and display-change/resume rechecks.
- `docs/ui.md` — `flyout.rs`, `settings_ui.rs`, `overlay.rs`, `theme.rs`, and
  `win.rs` layout, custom controls, DPI/theme handling, and GDI cleanup.
- `docs/hardware-testing.md` — monitor layout, asleep-display error codes,
  smoke/memory scripts, config/registry restore procedures, known limits, and v1
  out-of-scope features.

## Contracts to keep in sync

- CLI flags, bounds, and help text: `src/cli.rs` and `README.md`.
- Default settings, bounds, and validation: `src/config.rs` and `README.md`.
- Night mode Kelvin range (`2500–6250 K`, `250 K` steps, `6500 K` = off,
  default `4000 K`): `src/night_mode.rs`, `src/config.rs`, and `README.md`.
- Window class names, config path, and Run key/value: `scripts/smoke-test.ps1`
  and docs.
- Hotkey capture messages, `Hotkey` parsing/formatting, and registration status.
- Verified claims in `README.md` must only describe checks that actually ran.

## Checks before finishing

- Run `cargo check`, `cargo test`, and `cargo build --release` (0 warnings, all
  tests passing).
- Run `.\scripts\smoke-test.ps1` with monitors awake when CLI, UI, hotkeys,
  settings, or DDC behavior changes.
- Update `README.md` (and relevant `docs/*.md`) if user-visible behavior,
  contracts, or verified results change.
- Leave the workspace clean: no temp/probe files, app stopped if you started
  it, hardware/config/registry/color matrix restored.
