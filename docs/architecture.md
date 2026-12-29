# Architecture and Data Flow

Reference for `main.rs`, `app.rs`, `worker.rs`, `monitor.rs`, `cli.rs`, and
`config.rs`.

## Build and packaging facts

- Rust 2021; direct dependencies are `windows-sys 0.59` and build-dependency
  `embed-resource 3`.
- `build.rs` reads `CARGO_PKG_VERSION` / `CARGO_PKG_DESCRIPTION` and generates
  `OUT_DIR/app.manifest` (syncing `version="MAJOR.MINOR.PATCH.0"` from
  `assets/app.manifest`, which enables `PerMonitorV2` DPI awareness and Common
  Controls v6) and `OUT_DIR/twinkle-lite.rc` (embedding icon ID `1` from
  `assets/twinkle.ico`, manifest ID `24`, and a `1 VERSIONINFO` PE resource).
  `tools/make_icon.py` regenerates the icon using only the Python standard
  library.
- Release packaging lives in `packaging/innosetup/twinkle-lite.iss` (Inno Setup
  6, immutable `AppId` GUID `{6C7AC7CC-0B32-46DA-808F-BBA11DFE75C9}` — never
  change after v1.0.0), `packaging/winget/`, `packaging/scoop/`, and
  `scripts/package-release.ps1`. GitHub Actions workflows live in
  `.github/workflows/ci.yml` and `.github/workflows/release.yml`.
- The installer defaults to per-user (`PrivilegesRequired=lowest` with
  `PrivilegesRequiredOverridesAllowed=dialog`), always registers `App Paths`
  under `HKA`, and keeps the optional autostart entry in `HKCU` (shared with
  `config::autostart`). On upgrade the autostart task follows the current Run
  value and Windows' startup switch, not the previous task choice; ticking it
  also clears a switched-off `StartupApproved` record, except in a silent install
  that did not ask for the task; unticking it, or uninstalling, removes the
  value only if it starts the installed copy. The installer gracefully closes any running
  instance via `WM_CLOSE` + Restart Manager before installing or uninstalling.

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
| Windows startup switch | `HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run` → `TwinkleLite` (binary; odd first byte = switched off, missing = on) |
| CLI IPC | `WM_COPYDATA` to host, magic `0x54574C54` (`TWLT`), reply through a temp reply file |
| Default step | 10 (valid range 1–25) |
| Default night mode target | `4000 K` (warm range `2500–6250 K` in `250 K` steps; `6500 K` = off; last on/off state restored on launch) |
| Default hotkeys | `Ctrl+Alt+Up` (brighten), `Ctrl+Alt+Down` (dim); unassigned for turn off displays and night mode (`Warmer`, `Cooler`, `Toggle night mode`) |

## `src/main.rs`

- Entry point with `#![windows_subsystem = "windows"]`.
- Parses local `--Help` / `--Version` before acquiring the mutex.
- Creates the single-instance mutex `Local\TwinkleLite.SingleInstance`:
  - A second instance forwards its arguments to the host through
    `cli::forward_to_running`; no arguments becomes `--Show`.
  - First-launch behavior: `--Show`, `--Settings`, `--Minimized` start normally;
    `--Quit`, `--Help`, `--Version` exit 0; `--List` and actions print
    `"Twinkle Lite is not running. Start Twinkle Lite first."` and exit 1;
    invalid arguments exit 1.
- Registers window classes, loads the icons embedded by `build.rs`, creates the hidden host window, loads
  config, spawns the DDC worker, builds `App`, registers hotkeys, starts the
  initial scan, and runs the message loop. Settings messages are routed through
  `IsDialogMessageW` for tab/arrow key handling.

## `src/app.rs`

- Owns `App`: host window, theme state, config, cached display list,
  worker channels, tray icon, optional flyout/settings/overlay states,
  `night_mode: NightModeController`, hotkey status/errors
  (`[_; HotkeyAction::COUNT]`), and CLI request queue.
- Host window procedure handles tray callbacks, hotkeys (`WM_HOTKEY`), worker
  events (`WM_WORKER_EVENT`), CLI `WM_COPYDATA`, rescan and night-mode ownership
  recheck triggers (`WM_DISPLAYCHANGE`, power resume), theme changes,
  timers, and shutdown (`WM_ENDSESSION`, `WM_CLOSE`, `WM_DESTROY`).
- **Hotkeys**: registered on the host window with `MOD_NOREPEAT` using IDs
  `HOTKEY_BRIGHTEN_ID = 1`, `HOTKEY_DIM_ID = 2`, `HOTKEY_MONITORS_OFF_ID = 3`,
  `HOTKEY_WARMER_ID = 4`, `HOTKEY_COOLER_ID = 5`, `HOTKEY_NIGHT_MODE_ID = 6`
  via `HotkeyAction`. Night mode hotkeys dispatch independently of the DDC
  worker. During Settings capture, global hotkeys are unregistered;
  `end_hotkey_capture` re-registers them. Runtime failures (shortcut already in
  use) are stored as status and shown in Settings, not panics.
- **DPI**: every window reads `win::primary_dpi()` when it opens. Settings also
  handles `WM_DPICHANGED` in `settings_ui.rs`.
- **Timers**: `TIMER_SAVE` (400 ms), `TIMER_RESCAN` (500 ms, or a scan retry), `TIMER_TRIM`
  (500 ms), and `TIMER_MONITORS_OFF` (waits for hotkey key release before
  posting `WM_SYSCOMMAND` / `SC_MONITORPOWER = 2` to the host window).
  `trim_working_set_soon()` calls `SetProcessWorkingSetSize(-1, -1)` to return
  unused pages after closing UI or completing operations.
- **Scans**: `request_auto_scan` (launch, resume, display change) restores saved
  brightness. If `ScanFinished` is `incomplete`, it repeats at most three times
  after 1, 2, and 4 s and keeps the current list meanwhile. `request_scan` (user
  refresh) never restores or retries.
- **Saving**: a failed save stays dirty, is retried by the next save, and is
  shown in Settings through `save_error`.
- **Re-entrancy**: use `with_modal` / `modal_active` around native popup menus,
  message boxes, and any synchronous Win32 call that can dispatch messages back
  into our window procedures (`CreateWindowExW`, `DestroyWindow`, `ShowWindow`,
  `SetWindowPos`, `SetForegroundWindow`, `SetFocus`, `SetCapture`,
  `ReleaseCapture`) to prevent overlapping `&mut App` borrows. Always handle
  `WM_NCDESTROY` before checking `modal_active()` so cleanup runs during modal
  loops. `WM_KILLFOCUS` is dropped inside `with_modal`, so call
  `cancel_hotkey_capture()` before moving focus there. Host messages are ignored
  while a menu or message box is open: `WM_COPYDATA` returns `COPYDATA_BUSY`, and
  queued worker events are drained afterward.
- **Coordination**: `App::toggle_night_mode`, `App::turn_off_night_mode`, and
  `App::set_night_mode_kelvin` coordinate across hotkeys, the tray context menu
  (`Night mode` checkable item), the flyout, and Settings, syncing open UI
  surfaces via `settings_ui::sync_controls` and `flyout::on_night_mode_changed`.
  `App::refresh_theme` updates both flyout and Settings on `WM_SETTINGCHANGE` /
  `WM_THEMECHANGED`.
- **Exit cleanup**: `App::request_exit` unregisters hotkeys, restores/releases
  night mode via `night_mode.shutdown_restore()`, removes the tray icon, saves
  config, answers queued CLI callers with an error, clears `GWLP_USERDATA` before destroying the host, and posts quit.
  `WM_ENDSESSION` (`wparam != 0`) calls `request_exit()` when
  `ENDSESSION_CLOSEAPP` is set (Windows Restart Manager / installer upgrades)
  and otherwise calls `night_mode.shutdown_restore()` + `save_config_now()`.
  `WM_DESTROY` and `App::shutdown` also call `night_mode.shutdown_restore()`.
  After joining the worker, `shutdown` records and answers its last results.

## `src/worker.rs` and `src/monitor.rs`

- One `ddc-worker` thread owns all DDC/CI monitor handles and blocks on an mpsc
  command channel. The UI thread sends `Command` values and receives `Event`
  values after the worker posts `WM_WORKER_EVENT`.
- Never call `GetMonitorBrightness`, `SetMonitorBrightness`,
  `SetMonitorContrast`, `SetVCPFeature`, or other DDC functions from the UI
  thread; DDC calls can block for seconds.
- `MonitorHandle` is intentionally not `Send` and owns physical monitor handles;
  its `Drop` calls `DestroyPhysicalMonitors`. Use its methods/`contrast_pct()`
  rather than exposing or moving handles.
- `monitor.rs` enumerates active displays with `EnumDisplayMonitors`, sorts
  left-to-right, then top-to-bottom, then by GDI device name, and maps GDI
  device names to stable monitor device-path IDs and friendly names via
  `QueryDisplayConfig` / `DisplayConfigGetDeviceInfo` (retried if the topology
  changes between calls). Always persist and
  compare stable IDs, not `MonitorNum` positions.
- The worker remembers the brightness it last set per display. These values
  override the saved values in a scan request, so a restore cannot undo a change
  that was queued before the scan.
- Brightness hotkey presses are combined: after the first, the worker collects
  more until they pause for `HOTKEY_SETTLE` (100 ms), then writes each display
  once. Steps clamp individually, and any other command ends the burst and runs
  after it. Panel and CLI changes are not delayed.
- No startup VCP capability scan. Brightness/contrast are read when a display
  is opened (contrast is optional). Raw `--VCP` writes re-read hardware values
  for codes `0x10` and `0x12`. Percentage scaling lives in `pct_from_raw` /
  `raw_from_pct` (unit-tested).

## `src/cli.rs`

- Pure parser `cli::parse(&[String])` returns `Parsed` or `Err(String)`. Flags
  are case-insensitive and accept `--Flag=value` and `--Flag value`. See
  `README.md` for the full user-facing flag table.
- Later selectors/operations override earlier ones; `--Help` / `--Version` /
  `--List` take precedence after parsing. Keep validation messages and exit
  code 1 behavior intact, and add parser tests for any new flags or bounds.
- `forward_to_running` finds the host window (up to 2.5 s), sends the reply
  path and NUL-separated arguments via `WM_COPYDATA`, and polls the reply file
  for up to 15 s. The host accepts only `twinkle-lite-*.reply` files in the
  temp folder, writes `OK\n<payload>` or `ERR\n<message>` atomically via `.tmp`,
  and processes queued CLI requests in order after completing the worker op. If
  the host answers `COPYDATA_BUSY`, the sender retries for 1.5 s and then reports
  that the app is busy.
- Keep `help_text()` in sync with `README.md`.

## `src/config.rs`

- INI format: `[General]` (`Step`, `HotkeyBrighten`, `HotkeyDim`,
  `HotkeyMonitorsOff`, `NightModeKelvin`, `NightModeOn`, `HotkeyWarmer`, `HotkeyCooler`,
  `HotkeyNightMode`, `RestoreBrightness`, `ShowOverlay`) and
  `[Display: <stable ID>]` (`Brightness`, optional `Name`).
- `Settings::load` accepts UTF-8 (with or without BOM) and UTF-16 with BOM. Other
  text is decoded with replacement characters. After that, or after a read error
  other than "not found", the first save copies the old file to
  `settings.ini.bak`.
- INI parsing is tolerant: missing file gives defaults; unknown lines/keys
  are ignored; invalid hotkeys are ignored with stderr output; booleans accept
  `1/true/yes/on` and `0/false/no/off`; `Step` clamps to `1–25`;
  `NightModeKelvin` clamps to `2500–6250` and rounds to the nearest `250 K`
  step (missing/malformed defaults to `4000`); brightness clamps to `0–100`.
  `Settings::save` writes `settings.ini.tmp` then renames.
- `HotkeyAction` (`Brighten`, `Dim`, `MonitorsOff`, `Warmer`, `Cooler`,
  `NightModeToggle`) is the shared 6-action enum (`COUNT = 6`, `ALL`,
  `hotkey_id()`, `from_hotkey_id()`, `status_label()`) used with
  `Settings::hotkey()` / `set_hotkey()` across `app.rs` and `settings_ui.rs`.
- `Settings::reset_general` resets General settings to defaults (including
  `NightModeKelvin = 4000`, `NightModeOn = 0`, and clearing optional hotkeys) while preserving
  saved per-display preferences. Reset defaults in Settings calls this after
  turning night mode off.
- `Hotkey` stores Win32 modifier bits and a virtual-key code; display order is
  `Ctrl+Alt+Shift+Win+Key`. Only `F1`–`F24` are allowed without a modifier;
  modifier-only keys and `Esc` are rejected; duplicate bindings are rejected in
  Settings.
- `autostart` reads/writes the exact `HKCU` Run value using the current
  executable path. `is_enabled` is true only if the value starts this executable
  and Windows' startup switch (`StartupApproved`) is not off, so a value left by a
  moved copy shows as off. Turning autostart on deletes a switched-off
  `StartupApproved` record; turning it off leaves that record alone. Handle registry failures with existing `Err` messages and
  never write either value during normal startup.
