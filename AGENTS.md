# AGENTS.md — Twinkle Lite repository guide

This file is the working guide for coding agents in this repository. Read
`README.md` for user-facing behavior and verified test results.

## Project summary

Twinkle Lite is a low-memory Windows tray app for DDC/CI monitor brightness,
contrast, and manual desktop-wide night mode warmth. It is a replacement for
Twinkle Tray, built as one Rust process with raw Win32 calls and no web view,
GUI toolkit, installer, or runtime dependencies other than Windows system DLLs.
The design goal is minimal idle memory and CPU: one hidden host window, one
blocking DDC worker thread, on-demand Magnification API loading, and on-demand
UI windows (destroyed when closed).

Current size: about 9,300 lines of Rust across 12 modules. Release binary:
`target/release/twinkle-lite.exe` (about 388 KB).

## Repository facts

- Platform: Windows 10/11 x64. The current workspace is a Windows machine used
  with Git Bash and PowerShell.
- Rust 2021. Direct dependencies are only `windows-sys 0.59` (with the features
  listed in `Cargo.toml`) and build-dependency `embed-resource 3`.
- There is no CI configuration and no installer.
- The release profile uses `opt-level = "s"`, LTO, one codegen unit,
  `panic = "abort"`, and symbol stripping. Keep the binary small.
- `build.rs` embeds `resources.rc`: icon ID `1` (`assets/twinkle.ico`) and
  manifest ID `24` (`assets/app.manifest`). The manifest enables
  `PerMonitorV2` DPI awareness and Common Controls v6. `tools/make_icon.py`
  regenerates the icon with the Python standard library.
- No network calls or telemetry.

## Build and checks

Use standard Cargo commands from the repository root:

```powershell
cargo check
cargo test
cargo build --release
```

Expected baseline: `cargo check` and release build have 0 warnings; `cargo test`
passes 29/29 pure unit tests (CLI parsing, hotkey parsing, INI handling, DDC
percentage scaling, night mode state machine and matrix invariants). Unit tests
do not touch hardware, the desktop color matrix, or user settings.

For UI, CLI, hotkey, autostart, or DDC changes, also run the hardware smoke test
when monitors are awake:

```powershell
.\scripts\smoke-test.ps1
```

For memory measurements:

```powershell
.\scripts\measure-memory.ps1 -ProcessName "twinkle-lite" -Label "Twinkle Lite idle" -Seconds 30
```

The scripts use Windows PowerShell (`powershell.exe`). In Git Bash, invoke them
with `powershell.exe -NoProfile -ExecutionPolicy Bypass -File script.ps1`.
Native Windows programs with `/` switches may need `MSYS2_ARG_CONV_EXCL='*'`.

## Runtime layout and identifiers

| Item | Value |
| --- | --- |
| Host window class / title | `TwinkleLite.Host` / `Twinkle Lite` |
| Flyout class | `TwinkleLite.Flyout` |
| Settings class | `TwinkleLite.Settings` |
| Hotkey capture control class | `TwinkleLite.Hotkey` |
| Custom slider control class | `TwinkleLite.Slider` |
| Overlay class | `TwinkleLite.Overlay` |
| Single-instance mutex | `Local\TwinkleLite.SingleInstance` |
| Config file | `%APPDATA%\Twinkle Lite\settings.ini` |
| Autostart value | `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` → `TwinkleLite` = `"<exe>" --minimized` |
| CLI IPC | `WM_COPYDATA` to host, magic `0x54574C54` (`TWLT`), reply through a temp reply file |
| Default step | 10 (valid range 1–25) |
| Default night mode target | `4000 K` (warm range `2500–6250 K` in `250 K` steps; `6500 K` = off; starts off on launch) |
| Default hotkeys | `Ctrl+Alt+Up` (brighten), `Ctrl+Alt+Down` (dim); unassigned for turn off displays and night mode (`Warmer`, `Cooler`, `Toggle night mode`) |

The host window is hidden. The flyout, Settings window, and overlay are created
on demand and destroyed on close (`FlyoutState`, `SettingsState`, and
`OverlayState` are `Option`s on `App`). Keep it that way; permanent hidden UI
windows or polling loops will regress the memory target.

## Architecture and data flow

### `src/main.rs`

- Entry point with `#![windows_subsystem = "windows"]`.
- Parses local `--Help` / `--Version` before acquiring the mutex.
- Creates the single-instance mutex `Local\TwinkleLite.SingleInstance`.
  - A second instance forwards its arguments to the host through
    `cli::forward_to_running`; no arguments becomes `--Show`.
  - First-launch behavior: `--Show`, `--Settings`, `--Minimized` start normally;
    `--Quit`, `--Help`, `--Version` exit 0; `--List` and actions print
    "Twinkle Lite is not running. Start Twinkle Lite first." and exit 1; invalid
    arguments exit 1.
- Registers window classes, embeds icons, creates the hidden host window, loads
  config, spawns the DDC worker, builds `App`, registers hotkeys, starts the
  initial scan, then runs the message loop. Settings messages are routed through
  `IsDialogMessageW` for tab/arrow key handling.

### `src/app.rs`

- Owns `App`: host window, DPI and theme state, config, cached display list,
  worker channels, tray icon, optional flyout/settings/overlay states,
  `night_mode: NightModeController`, hotkey status/errors (`[_; HotkeyAction::COUNT]`),
  and CLI request queue.
- Host window procedure handles tray callbacks, hotkeys (`WM_HOTKEY`), worker
  events (`WM_WORKER_EVENT`), CLI `WM_COPYDATA`, rescan and night-mode ownership
  recheck triggers (`WM_DISPLAYCHANGE`, power resume), theme/DPI changes,
  timers, and shutdown (`WM_ENDSESSION`, `WM_CLOSE`, `WM_DESTROY`).
- Hotkeys are registered on the host window with IDs `HOTKEY_BRIGHTEN_ID = 1`,
  `HOTKEY_DIM_ID = 2`, `HOTKEY_MONITORS_OFF_ID = 3`, `HOTKEY_WARMER_ID = 4`,
  `HOTKEY_COOLER_ID = 5`, and `HOTKEY_NIGHT_MODE_ID = 6` via `HotkeyAction`
  with `MOD_NOREPEAT`. Night mode hotkeys dispatch independently of the DDC
  worker. During Settings capture the global hotkeys are unregistered;
  `end_hotkey_capture` re-registers them. Runtime failures (shortcut already in
  use) are stored as status and shown in Settings, not panics.
- Debounced/one-shot timers: `TIMER_SAVE` (400 ms), `TIMER_RESCAN` (500 ms),
  `TIMER_TRIM` (500 ms), and `TIMER_MONITORS_OFF` (waits for hotkey key release
  before posting `WM_SYSCOMMAND` / `SC_MONITORPOWER = 2` to the host window).
  `trim_working_set_soon()` calls `SetProcessWorkingSetSize(-1, -1)` to return
  unused pages after closing UI or completing operations.
- Use `with_modal` / `modal_active` around native popup menus, message boxes,
  and any synchronous Win32 call that can dispatch messages back into our
  window procedures (`CreateWindowExW`, `DestroyWindow`, `ShowWindow`,
  `SetWindowPos`, `SetForegroundWindow`, `SetFocus`, `SetCapture`,
  `ReleaseCapture`). This prevents overlapping `&mut App` borrows. Handle
  `WM_NCDESTROY` before the `modal_active()` check in window procedures so
  cleanup still runs during modal loops.
- `App::toggle_night_mode`, `App::turn_off_night_mode`, and
  `App::set_night_mode_kelvin` coordinate night mode actions across hotkeys,
  the tray context menu (`Night mode` checkable item), the flyout, and
  Settings, keeping both open UI surfaces synced via `settings_ui::sync_controls`
  and `flyout::on_night_mode_changed`.
- `App::refresh_theme` updates both the flyout (`flyout::on_theme_changed`) and
  Settings (`settings_ui::on_theme_changed`) on `WM_SETTINGCHANGE` /
  `WM_THEMECHANGED`.
- `App::request_exit` unregisters hotkeys, restores/releases night mode via
  `night_mode.shutdown_restore()`, removes the tray icon, saves config, clears
  `GWLP_USERDATA` before destroying the host, and posts quit. `WM_ENDSESSION`
  (when `wparam != 0`), `WM_DESTROY`, and `App::shutdown` also call
  `night_mode.shutdown_restore()`.

### `src/night_mode.rs`

- Pure state machine (`NightModeController<B: ColorBackend>`) plus a small Win32
  adapter (`Win32ColorBackend`). Unit tests use `FakeBackend` and never touch
  the real desktop color matrix.
- `Win32ColorBackend` loads `Magnification.dll` dynamically via `LoadLibraryW` /
  `GetProcAddress` on demand and releases it with `MagUninitialize` +
  `FreeLibrary` whenever night mode turns off or loses ownership. Keep it
  dynamically loaded (do not statically link `Magnification.dll` functions into
  the IAT) so idle startup memory stays unaffected.
- Uses a documented 17-entry `KELVIN_GAIN_TABLE` (`2500–6500 K` in `250 K`
  steps, normalized to `[1.0, 1.0, 1.0]` at `6500 K`). Every 5×5
  `MAGCOLOREFFECT` matrix is derived directly from the original `baseline`
  (`matrix_from_baseline`), preserving alpha, black offset, and homogeneous
  coordinate `[4][4]`; never multiply successive adjustments.
- Before every change or restore, reads the current desktop matrix and verifies
  ownership against `last_applied` / `baseline` (`MATRIX_TOLERANCE = 1e-4`). If
  another app's Magnification color filter is active or took over, relinquishes
  control without overwriting it and reports the conflict.
- Verifies writes via readback before updating `active_kelvin` or persisting
  `NightModeKelvin`. Exposes `warmer()`, `cooler()`, `toggle(saved_kelvin)`,
  `set_kelvin(kelvin)` (used by UI sliders; normalizes to `2500–6250 K` in
  `250 K` steps, activates if off, and returns `NoOp` when already at the target
  step), `turn_off()`, and `active_kelvin()`. Failed restores keep a retryable
  error (`restore_error`) visible in Settings so the user can retry via the
  `Turn off night mode` button.
- `recheck_ownership()` runs on `WM_DISPLAYCHANGE` and `WM_POWERBROADCAST`
  resume; if Windows cleared the effect, transitions to Off and releases the
  API so the next toggle restores the saved warm target. Never add a polling
  timer or a second worker thread.

### `src/worker.rs`, `src/monitor.rs`

- One `ddc-worker` thread owns all DDC/CI monitor handles and blocks on an mpsc
  command channel. The UI thread sends `Command` values and receives `Event`
  values after the worker calls `PostMessageW(WM_WORKER_EVENT)`.
- Never call `GetMonitorBrightness`, `SetMonitorBrightness`, `SetMonitorContrast`,
  `SetVCPFeature`, or other DDC functions from the UI thread. DDC calls can block
  for seconds; all access goes through worker commands.
- `MonitorHandle` is intentionally not `Send` and owns physical monitor handles;
  its `Drop` calls `DestroyPhysicalMonitors`. Use its methods/`contrast_pct()`
  rather than exposing or moving handles.
- `monitor.rs` enumerates active displays with `EnumDisplayMonitors`, sorts them
  left-to-right, then top-to-bottom, then by GDI device name. It maps GDI device
  names to stable monitor device-path IDs and friendly names using
  `QueryDisplayConfig` / `DisplayConfigGetDeviceInfo`. Persist and compare stable
  IDs, not `MonitorNum` positions.
- There is no startup VCP capability scan. Brightness/contrast are read when a
  display is opened; contrast is optional. Raw `--VCP` writes re-read hardware
  values for codes `0x10` and `0x12`. Percentage conversions live in
  `pct_from_raw` / `raw_from_pct` and are unit-tested.

### `src/cli.rs`

- Pure parser `cli::parse(&[String])` produces `Parsed` values and `Err(String)`
  messages. Flags are case-insensitive and accept `--Flag=value` and
  `--Flag value` forms.
- Supported: `--List`, `--MonitorNum=N` (1-based), `--MonitorID=TEXT`
  (case-insensitive substring), `--All`, `--Set=0..100`, `--Offset=-30..30`,
  `--VCP=CODE:VALUE`, `--Overlay`, `--Panel`, `--Show`, `--Settings`, `--Quit`,
  `--Minimized`, `--Help`, `--Version`.
- Later selectors/operations override earlier ones. `--Help` / `--Version` /
  `--List` take precedence after parsing. Keep validation messages and exit code
  1 behavior intact. Add parser tests for any new flags or bounds.
- `forward_to_running` finds the host window (up to 2.5 s), sends the reply path
  and NUL-separated arguments via `WM_COPYDATA`, and polls the reply file for up
  to 15 s. The host accepts only `twinkle-lite-*.reply` files in the temp folder.
  It writes `OK\n<payload>` or `ERR\n<message>` atomically via a `.tmp` file. The
  host processes queued CLI requests in order and completes the worker operation
  before replying.
- Help text is in `help_text()`; update it and `README.md` when flags change.

### `src/config.rs`

- INI format: `[General]` with `Step`, `HotkeyBrighten`, `HotkeyDim`,
  `HotkeyMonitorsOff`, `NightModeKelvin`, `HotkeyWarmer`, `HotkeyCooler`,
  `HotkeyNightMode`, `RestoreBrightness`, `ShowOverlay`;
  `[Display: <stable ID>]` sections with `Brightness` and optional `Name`.
- `Settings::load` is tolerant: missing file gives defaults; unknown lines/keys
  are ignored; invalid hotkeys are ignored with stderr output; booleans accept
  `1/true/yes/on` and `0/false/no/off`; `Step` is clamped to 1–25;
  `NightModeKelvin` is clamped to `2500–6250` and rounded to the nearest `250 K`
  step (missing/malformed defaults to `4000`); brightness is clamped to 0–100.
  `Settings::save` writes `settings.ini.tmp` then renames.
- `HotkeyAction` (`Brighten`, `Dim`, `MonitorsOff`, `Warmer`, `Cooler`,
  `NightModeToggle`) is the shared 6-action enum (`COUNT = 6`, `ALL`,
  `hotkey_id()`, `from_hotkey_id()`, `status_label()`) used with
  `Settings::hotkey()` / `set_hotkey()` across `app.rs` and `settings_ui.rs`.
- `Settings::reset_general` resets General settings to defaults (including
  `NightModeKelvin = 4000` and clearing optional hotkeys) while preserving saved
  per-display preferences. Reset defaults in the UI uses this after turning
  night mode off.
- `Hotkey` stores Win32 modifier bits and a virtual-key code. Display order is
  `Ctrl+Alt+Shift+Win+Key`. Only `F1`–`F24` are allowed without a modifier;
  modifier-only keys and `Esc` are rejected; duplicate bindings are rejected in
  the Settings UI.
- `autostart` reads/writes the exact `HKCU` Run value shown above using the
  current executable path. Handle registry failures with the existing `Err`
  messages and do not write the Run value during normal app startup.

### UI modules

- `src/flyout.rs`: custom GDI popup with Brightness/Contrast tabs, an `All`
  slider, one slider per display, an always-visible `Night mode` section (with
  a pill On/Off toggle switch, status/Kelvin readout, and live `2500–6250 K`
  Kelvin slider in `250 K` steps that activates night mode on drag/click),
  Refresh, Esc close, outside-click close, and a gear button that opens
  Settings. Brightness/contrast slider drags update hardware through worker
  commands; external/CLI changes refresh open UI via `on_data_changed`, and
  external night mode changes refresh via `on_night_mode_changed`.
- `src/settings_ui.rs`: dark/light-themed top-level Settings window following
  Windows `AppsUseLightTheme` (with DWM dark titlebar via `apply_popup_dwm` and
  app icon) using a 3-card layout (Display controls, Night mode, Behavior).
  All interactive controls are dark/light-styled: custom `TwinkleLite.Slider`
  controls (mouse + keyboard arrows/Home/End/PageUp/PageDown) for brightness
  step (`ID_STEP_TRACK`, 1–25) and night mode color temperature
  (`ID_NIGHT_KELVIN_TRACK`, `2500–6250 K` in `250 K` steps; updates live when
  active or updates saved `NightModeKelvin` when off), six rebindable
  `TwinkleLite.Hotkey` capture controls mapped via `HotkeyAction` with
  cross-action duplicate checking, night mode status text and an owner-drawn
  toggle button (`ID_NIGHT_MODE_TOGGLE`, labeled `Turn on night mode` when off
  and `Turn off night mode` when active or restore failed), owner-drawn
  checkboxes (`ID_RESTORE`, `ID_OVERLAY`, `ID_AUTOSTART` with cached autostart
  state), owner-drawn `Reset defaults` (which also turns night mode off), and
  accent `Close` (`DM_GETDEFID` default). Capture shows "Press keys..." and
  errors in red; `Esc` cancels, `Delete`/`Backspace` clears. Closing the window
  or the titlebar X while capturing must restore hotkey registration
  (`App::close_settings` / `end_hotkey_capture`). Settings is raised above
  other windows when opened from the background. It exposes `refresh_status`,
  `sync_controls`, `on_theme_changed`, `present_settings`, etc.
- `src/overlay.rs`: layered, topmost, click-through, no-activate popup showing
  either a DDC/CI level bar (`OverlayContent::Level` via `show`) or text-only
  night mode status (`OverlayContent::Text` via `show_text`, e.g.
  `Night mode · 3500 K` / `Night mode off` without a percentage) or errors for
  about 1.3 s; destroys itself on its hide timer.
- `src/theme.rs`: dark/light `Palette` (flyout/overlay) and `SettingsPalette`
  (Settings window and controls) selected from Windows `AppsUseLightTheme`, GDI
  drawing helpers (`fill_rect` via Win32 `FillRect`, `fill_round_rect`,
  `stroke_round_rect`, `draw_toggle_switch`, `draw_checkmark`, buffered paint),
  and DWM corner/dark-mode helpers. Use `scale(px, dpi)` for layout pixels; DPI
  is per-monitor v2. Follow existing cleanup of fonts, pens, and brushes; do
  not leak GDI objects.
- `src/win.rs`: shared conversion/DPI/layout helpers (`wide`, `from_wide`,
  `scale`, `work_area`, `center_on_work_area`, `outer_size`, module instance)
  and message constants (`WM_TRAYICON`, `WM_WORKER_EVENT`). Keep helper
  signatures minimal and warning-free.

## Coding conventions and invariants

- Use raw `windows-sys` APIs directly, matching the existing explicit types and
  casts (`BS_OWNERDRAW as u32 | WS_TABSTOP`, `DwmSetWindowAttribute` u32
  attribute IDs, etc.). If a new Win32 API needs another `windows-sys` feature,
  add only that feature to `Cargo.toml`.
- Window procedures are `unsafe extern "system" fn`. Keep all unsafe Win32 calls
  in explicit `unsafe` blocks/functions; do not introduce a wrapper crate or GUI
  toolkit.
- Keep the UI thread non-blocking. Add worker commands/events for any new DDC
  operation. Keep worker events small and post `WM_WORKER_EVENT` after sending.
- Preserve the single-process, event-driven design. Do not add polling timers,
  background threads, persistent hidden windows, or extra runtime services.
- Validate user input at parser/config boundaries. Keep bounds and error strings
  consistent across CLI, Settings, config clamping, and README.
- Clean up Win32 resources on all paths: unregister hotkeys, restore and
  uninitialize night mode (`MagUninitialize` + `FreeLibrary`), remove tray icon,
  destroy owned windows, delete GDI objects, join/stop the worker on exit.
- Config writes should go through `app.schedule_save()` for debounced user
  changes or `app.save_config_now()` before close/exit. Do not write config on
  every slider tick.
- Keep compiler warnings at zero. Remove dead code rather than adding
  `#[allow(dead_code)]`. Prefer existing shared helpers over duplicate code.
- Preserve config backward compatibility and tolerant parsing; add/extend unit
  tests for config and CLI changes.

## Contracts to keep in sync

- CLI flag list, bounds, and help text: `src/cli.rs`, `README.md`.
- Default settings and validation: `src/config.rs`, `README.md`.
- Night mode Kelvin range, step, default, and behavior: `src/night_mode.rs`,
  `src/config.rs`, `README.md`.
- Window class names, config path, Run key/value: used by scripts and tests; do
  not rename without updating `scripts/smoke-test.ps1` and docs.
- Hotkey behavior: capture UI messages, `Hotkey` parsing, startup registration,
  and Saved config display format.
- Verified claims in `README.md` should only describe checks that actually ran.

## Testing with real hardware and the user's PC

This workspace is on the user's real Windows computer with three LG UltraGear
DDC/CI monitors. Hardware tests change real monitor settings and can read/write
the real config/registry.

- Always save and restore brightness/contrast for every value you change. The
  current test baseline is all displays at brightness 30 and contrast 70.
- At the time of writing, `--List` reports: MonitorNum 1 = `\\.\DISPLAY2`
  (left portrait, UID4355), MonitorNum 2 = `\\.\DISPLAY1` (primary 2560x1440,
  UID4357), MonitorNum 3 = `\\.\DISPLAY5` (right portrait, UID12355). Query
  `--List` before relying on numbers; layout changes can change the order.
- Asleep monitors reject DDC calls with `0xC0262583` (decimal 3223725443,
  `ERROR_GRAPHICS_I2C_ERROR_RECEIVING_DATA`) or error 31. This is expected;
  Twinkle Lite reports the error and does not crash. Send real mouse/keyboard
  input to wake displays before hardware checks.
- The installed original Twinkle Tray may be running from the Microsoft Store
  and uses 4–5 processes at times. Do not stop, modify, or reconfigure it; it is
  only a memory comparison target. Measure it with
  `scripts/measure-memory.ps1 -ProcessName "Twinkle Tray" ...` if needed.
- `scripts/smoke-test.ps1` defaults to `-MonitorNum 2`; it saves and restores
  that monitor's brightness, starts Twinkle Lite minimized if it is not running
  (and quits it afterward), and closes only Settings/Flyout windows it opened.
  If Settings or the flyout is already open at start, it skips UI open/close
  checks and leaves the existing window alone. Run it with monitors awake.
- Settings UI, hotkey, night mode, overlay, and autostart tests require real
  input, Magnification API calls, or registry/config writes. Before modifying
  `%APPDATA%\Twinkle Lite\settings.ini`, back up the user's existing config and
  restore it afterward (or restore defaults if none existed). Ensure no
  `TwinkleLite` Run value is left behind unless already set, leave the desktop
  Magnification color matrix at identity, restore monitor brightness/contrast,
  and stop any Twinkle Lite process you started (if an instance was already
  running before rebuilding `target/release/twinkle-lite.exe`, quit it cleanly
  with `--Quit`, rebuild, and relaunch it afterward). Test scripts/helpers
  created in temp or scratch must be deleted afterward; do not add probe
  projects or temp files to the repo.

## Known limits and out of scope for v1

Not verified end-to-end: physical tray-icon mouse click, physical monitor
unplug/reconnect/restore, real OS suspend/resume, HDR displays, full-screen
exclusive games, light-theme visual rendering, and UI Automation accessibility.

Out of scope for v1: schedules, sunset/location automation, independent
per-monitor night mode temperatures, per-app profiles, monitor rename/reorder
UI, gamma dimming, localization, installer/MSIX packaging, code signing,
auto-update, and UIA accessibility peers. Do not build these unless the user
explicitly asks.

## Checks before finishing

- Run `cargo check`, `cargo test`, and `cargo build --release` for code changes;
  keep 0 warnings and all tests passing.
- Run `scripts/smoke-test.ps1` when CLI, UI, hotkeys, settings, or DDC behavior
  changes, with monitors awake.
- Update `README.md` if user-visible behavior, commands, settings, or verified
  results change.
- Leave the workspace clean: no temp/probe directories, no stray test scripts,
  app stopped if you started it, hardware and user config/registry restored.
