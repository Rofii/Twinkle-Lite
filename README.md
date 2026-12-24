# Twinkle Lite

A tiny native Windows tray app for DDC/CI monitor brightness and contrast, built
as a low-memory replacement for Twinkle Tray. One Rust/raw-Win32 process with no
web view, no GUI toolkit and no idle polling.

- Release binary: `target/release/twinkle-lite.exe` (about 388 KB)
- Verified idle memory: **0.29 MB working set / 2.73 MB private** (one process;
  3.98 MB working set / 3.02 MB private while night mode is active)
- Verified against original Twinkle Tray: **360.28 MB working set / 308.95 MB private**
  across 4 running processes at measurement time — over **99% less working set**
  and **99% less private memory**
- Zero idle CPU over a 30-second soak (CPU time delta 0.000 s, both idle and
  with night mode active)
- `cargo test`: 29/29 pass; release build has 0 warnings

## Features

- System tray icon. Left click toggles the panel; right click opens a native menu
  (`Brightness controls`, `Settings...`, `Night mode`, `Turn off displays`,
  `Refresh displays`, `Start with Windows`, `Exit`).
- Custom-drawn panel with `Brightness` and `Contrast` tabs, an `All displays`
  slider, one slider per detected DDC/CI display, and an always-visible
  `Night mode` section with an On/Off toggle switch and live Kelvin slider
  (`2500–6250 K` in `250 K` steps). Click or drag any slider. Refresh rescans
  displays. `Esc` or clicking outside closes the panel.
- Global hotkeys, default `Ctrl+Alt+Up` (brighten) and `Ctrl+Alt+Down` (dim), with
  a short on-screen level overlay, plus an optional `Turn off shortcut` (unassigned
  by default) that puts all displays to sleep via Windows `SC_MONITORPOWER`. Step
  size is configurable from 1 to 25.
- Manual desktop-wide **Night mode** warmth filter (`2500–6500 K` in `250 K` steps)
  using the Windows Magnification API color matrix, loaded on demand and released
  when off. Starts off on every launch. Controlled from the flyout panel (On/Off
  toggle switch + live Kelvin slider), the tray menu, Settings (On/Off button +
  Color temperature slider), and three optional shortcuts (`Warmer`, `Cooler`,
  `Toggle night mode`, all unassigned by default).
- Dark/light-themed Settings window following Windows `AppsUseLightTheme`
  (including dark titlebar, custom-drawn sliders, checkboxes, buttons, and
  hotkey boxes): brightness step slider, night mode On/Off button and color
  temperature slider, hotkey rebinding for all six actions (Esc cancels,
  Delete/Backspace clears), restore-brightness checkbox, overlay checkbox, Start
  with Windows checkbox, Reset defaults, Close. Hotkey conflicts, invalid
  bindings, and night mode errors are shown in red without crashing.
- Saved brightness per stable display ID. Restores on launch/reconnect when
  enabled.
- Twinkle Tray-style command-line interface, forwarded to the running single
  instance.
- Light/dark palette follows Windows `AppsUseLightTheme` across both the panel
  and Settings.

## Build

Requirements: Windows 10/11 x64, Rust stable toolchain, MSVC linker.

```powershell
cargo test
cargo build --release
.\target\release\twinkle-lite.exe
```

No installer is included. Run the release exe directly, or enable
`Start with Windows` in Settings to add
`HKCU\Software\Microsoft\Windows\CurrentVersion\Run\TwinkleLite` with
`"<exe path>" --minimized`.

## Usage

Start with no arguments to run in the tray. `--minimized` is the same without
opening windows. `--Show` opens the brightness panel; `--Settings` opens Settings.

### Night mode

Night mode gives all connected displays one manual warmth control with no
schedules, location access, ambient sensing, or background polling.

1. Click the tray icon to open the panel and toggle **Night mode** on/off or
   drag its **Kelvin slider** (`2500–6250 K` in `250 K` steps; dragging the
   panel slider activates night mode live). You can also toggle it from the
   tray right-click menu or in **Settings...** (`Turn on night mode` /
   `Turn off night mode` and the **Color temperature** slider).
2. Optionally open **Settings...** (or run `twinkle-lite.exe --Settings`) to
   assign global shortcuts under **Night mode** (all three start unassigned so
   upgrades never claim existing key combinations). Suggested bindings:
   - **Warmer shortcut**: `Ctrl+Alt+Left` — lowers the target by 250 K (from Off,
     starts at `6250 K`; clamps at `2500 K`).
   - **Cooler shortcut**: `Ctrl+Alt+Right` — raises the target by 250 K (at
     `6500 K`, turns the filter off; from Off, does nothing).
   - **Toggle night mode**: `Ctrl+Alt+N` — switches between Off and the last
     remembered warm target (initially `4000 K`).

Example sequence: toggle night mode on (`4000 K`), press Warmer twice (`3750 K`,
then `3500 K`), toggle off (`Night mode off`), and toggle back on to return to
`3500 K`. `6500 K` represents unfiltered desktop color and turns the filter off
without overwriting the remembered warm target. When the overlay is enabled,
night mode displays `Night mode · 3500 K` or `Night mode off` without a brightness
percentage.

- **Approximate Kelvin semantics**: Kelvin values are approximate visual targets
  applied to the desktop image via a 5×5 Magnification color matrix derived from
  the unfiltered baseline. Monitor hardware white points, brightness, and contrast
  are left untouched, and different panels may look slightly different at the same
  target. Independent per-monitor temperatures are not included.
- **Other color filters**: Before writing, Twinkle Lite reads the current
  Magnification color matrix and leaves any existing Magnification color filter
  untouched, reporting the conflict instead. Twinkle Lite never disables Windows
  Night light or f.lux; running another gamma/ICC/Night light filter at the same
  time can stack visually.
- **Recovery**: Click **Turn off night mode** in Settings (or reset defaults or
  exit Twinkle Lite) to restore desktop colors even if a shortcut fails. In
  Windows 11 testing, exiting normally restored the exact baseline matrix, and
  forced process termination also caused Windows to automatically clear the
  Magnification color effect back to identity.

### Command-line reference

Send commands to the running instance:

| Flag | Meaning |
| --- | --- |
| `--List` | List detected DDC/CI displays and values |
| `--MonitorNum=N` | Select display N (1-based, left-to-right) |
| `--MonitorID=TEXT` | Select display by case-insensitive substring of stable ID |
| `--All` | Select all displays |
| `--Set=0..100` | Set brightness percent |
| `--Offset=-30..30` | Adjust brightness by percent offset (values outside -30..30 are rejected) |
| `--VCP=CODE:VALUE` | Raw DDC/CI VCP write (decimal or `0x` hex) |
| `--Overlay` | Show overlay after changing |
| `--Panel` | Open brightness panel after changing |
| `--Show` | Open brightness panel |
| `--Settings` | Open settings window |
| `--Quit` | Exit Twinkle Lite |
| `--Version` | Print version locally |
| `--Help` | Print help locally |

Flags also accept space-separated values (`--Set 45`). Examples:

```powershell
twinkle-lite.exe --List
twinkle-lite.exe --MonitorNum=2 --Set=45
twinkle-lite.exe --All --Offset=-10 --Overlay
twinkle-lite.exe --MonitorID=UID4357 --Set=55
twinkle-lite.exe --MonitorNum=1 --VCP=0x12:60
```

Exit codes: 0 on success (including `--Help`, `--Version`, and `--Quit` when the
app is not running); 1 for bad arguments, unknown monitor/ambiguous ID, invalid
value or out-of-range offset, or CLI commands that need the running app when it
is not running (including `--Bogus` on first launch). Errors are written to
stderr. When run directly in an interactive terminal, output is sent to the
shared console, but PowerShell may return to the prompt before the command
finishes. Pipe the output (for example `twinkle-lite.exe --List | Out-String`)
to wait for completion and get `$LASTEXITCODE`.

## Settings and data

- Config: `%APPDATA%\Twinkle Lite\settings.ini` (INI, saved atomically, tolerant
  of bad lines; display brightness keyed by stable monitor device path).
- Autostart: `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`, value
  `TwinkleLite`.
- Single instance mutex: `Local\TwinkleLite.SingleInstance`.
- No telemetry, network calls, or third-party runtime dependencies.

Default config:

```ini
[General]
Step=10
HotkeyBrighten=Ctrl+Alt+Up
HotkeyDim=Ctrl+Alt+Down
HotkeyMonitorsOff=
NightModeKelvin=4000
HotkeyWarmer=
HotkeyCooler=
HotkeyNightMode=
RestoreBrightness=1
ShowOverlay=1
```

## Verified results

Hardware used: Windows 11, three LG UltraGear displays connected via DDC/CI.
During testing all three were returned to brightness 30 and contrast 70.

### Memory and CPU

Measured with `scripts/measure-memory.ps1` on the release build. Original
Twinkle Tray had 4 processes present at scripted measurement time (a fifth
helper process exited during the session; earlier total was about 442.8 MB
working set / 386.5 MB private, so the comparison is still very conservative).

| State | Processes | Working set | Private bytes | Handles | Threads | CPU |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| Twinkle Tray (original, idle) | 4 | 360.28 MB | 308.95 MB | 2738 | 131 | 0.016 s / 5 s (~0.32% of one core) |
| Twinkle Lite idle (night mode off, 30 s soak) | 1 | 0.29 MB | 2.73 MB | 166 | 4 | 0.000 s / 30 s (0%) |
| Twinkle Lite night mode active (4000 K, 10 s soak) | 1 | 3.98 MB | 3.02 MB | 178 | 6 | 0.000 s / 10 s (0%) |
| Twinkle Lite after night mode off + trim (5 s soak) | 1 | 0.20 MB | 2.79 MB | 166 | 6 | 0.000 s / 5 s (0%) |
| Twinkle Lite panel open | 1 | 6.55 MB | 3.51 MB | 214 | 5 | 0 / 2 s |
| Twinkle Lite Settings open | 1 | 5.72 MB | 3.51 MB | 214 | 5 | 0 / 2 s |
| Twinkle Lite closed, after trim | 1 | 1.09 MB | 3.51 MB | 214 | 5 | 0 / 2 s |

Idle working set is well over 100× lower than the original; private bytes are over
100× lower. `Magnification.dll` is loaded on demand when night mode is activated
and unloaded on `MagUninitialize` when turned off, returning handles and working
set back to idle baseline.

### Functional checks

- `cargo test`: 29/29 pass (hotkey parse/format, bare-navigation-key rejection,
  INI round-trip/tolerance/old-INI compatibility, percentage scaling, CLI
  parser/errors and `--Offset` bounds, night mode Kelvin bounds/rounding,
  monotonicity/matrix invariants, zero-drift cycles, direct `set_kelvin`
  activation/ownership, fake-backend conflict, takeover, external clear, failed
  write, and retryable restore tests).
- Night mode on live Windows 11 desktop (standard-user x64, 3 LG UltraGear
  displays):
  - Verified `MagInitialize`, `MagGetFullscreenColorEffect`,
    `MagSetFullscreenColorEffect`, exact readback (`maxDiff = 0`), baseline
    restoration, `MagUninitialize`, and dynamic `Magnification.dll` load/unload
    across repeated cycles.
  - Verified forced termination (`TerminateProcess` / crash test): Windows
    automatically cleared the Magnification color effect back to identity.
  - Verified full example sequence (`Toggle` 4000 K → `Warmer` × 2 to 3500 K →
    `NightModeKelvin=3500` saved → `Toggle` off restores exact identity and
    unloads `Magnification.dll` → `Toggle` back on returns to 3500 K), `Warmer`
    from Off (`6250 K`), `Cooler` at `6500 K` turns off, `Cooler` from Off is a
    no-op, clamp at `2500 K`, overlay text rendering (`Night mode · 3500 K`, no
    `%`, suppressed when `ShowOverlay=0`), Settings `Turn off night mode` button
    and `Reset defaults`, duplicate shortcut rejection across all 6 actions,
    closing Settings during capture, `WM_DISPLAYCHANGE` / `WM_POWERBROADCAST`
    recheck, external Magnification conflict left untouched, `--Quit` while active
    restores identity, relaunch starts Off, and DDC/CI brightness/contrast
    remained unchanged on all three monitors.
- CLI on real hardware: `--List`, `--Set`, `--Offset` (positive and negative,
  ±30 allowed, ±31 rejected), `--All`, `--MonitorID` (path substring, short
  device, ambiguous rejection), `--VCP` brightness and contrast, `--Overlay`,
  `--Panel`, `--Version`, `--Help`, `--Quit`, `--Show`, `--Settings`; invalid
  flags/ranges exit 1 with clear errors, including a first launch of `--Bogus`
  with no instance running. Hardware values were independently confirmed with a
  separate read-only dxva2 probe.
- Panel UI (seen in screenshots): all three displays listed left-to-right,
  Brightness/Contrast tabs, All displays + per-monitor sliders, click and drag
  update hardware, live update when CLI changes values, Refresh rescans, Esc and
  outside click close it, gear opens Settings.
- Settings UI (seen in screenshots): step trackbar via mouse and Home/arrow keys
  saves immediately; checkboxes update config; Start with Windows writes and
  removes the exact Run value; hotkey capture accepted `Ctrl+Alt+Shift+F9` and
  `Ctrl+Alt+Shift+F10`, rejected a duplicate and a bare key with red messages,
  Esc cancels, Delete clears, Reset defaults restores defaults; Close button,
  Esc, titlebar X, and closing while capturing all restore hotkey registration.
- Global hotkeys injected as real key events changed all displays by the step and
  showed the overlay (screenshot captured at 40%); defaults and custom bindings
  both worked. With Settings set to `Step=15`, `Ctrl+Alt+Up` moved all displays
  30→45 and `Ctrl+Alt+Down` returned 45→30. Custom bindings
  (`Ctrl+Alt+Shift+F9` / `Ctrl+Alt+Shift+F10`) survived a quit/relaunch and still
  changed brightness after restart; Reset defaults restored the default
  bindings. Bare `Home`/`End`/`PageUp`/`PageDown` are rejected as hotkeys.
- Brightness restore on launch verified by setting saved config brightness to 50
  and observing hardware change from 45 to 50; with `RestoreBrightness=0`,
  hardware stayed at 30 while saved config held 37.
- Single instance: second process with no args opens the panel and exits in about
  37 ms; `--List`/`--Settings`/invalid args forward correctly.
- Tray callbacks tested by posting `NOTIFYICON_VERSION_4` callback messages to
  the host: left click toggled the panel; right-click menu appeared with all
  expected items and selecting `Settings...` via keyboard opened Settings.
- Stability: 40 panel open/close cycles, 10 Settings open/close cycles, and 5
  `WM_DISPLAYCHANGE` rescan triggers completed with zero failures; handles stayed
  216→216, GDI 25→25, USER 18→18, private bytes 3.57→3.58 MB.
- `scripts/smoke-test.ps1`: 10/10 checks pass on the final binary (it closes only
  windows it opened; with a panel pre-opened, the UI open/close checks were
  skipped and the pre-opened panel and app stayed open).

### Notes and limits

- When displays are asleep, Windows DDC/CI calls fail with
  `0xC0262583 ERROR_GRAPHICS_I2C_ERROR_RECEIVING_DATA` (or error 31). Real input
  wakes the displays and calls succeed; the app reports errors instead of
  crashing. Wake your monitors before running hardware tests.
- The panel is positioned against the primary work area. With an auto-hide
  taskbar, the work area changes while the taskbar is shown, so the panel can
  shift slightly; it repositions on the next data/refresh event.
- Not covered by automated tests: physical tray icon mouse click, physical
  monitor unplug/reconnect, real OS suspend/resume, HDR displays, full-screen
  exclusive games, and light-theme visual rendering.
- Out of scope for v1: schedules, per-app profiles, monitor rename/reorder UI,
  gamma dimming, localization, installer, auto-update, and UIA
  accessibility peers.

## Project layout

| Path | Purpose |
| --- | --- |
| `src/main.rs` | entry point, single-instance mutex, CLI dispatch, message loop |
| `src/app.rs` | host window, tray icon/menu, hotkeys, worker events, CLI handling |
| `src/flyout.rs` | custom-drawn brightness/contrast panel |
| `src/settings_ui.rs` | native Settings window and hotkey capture control |
| `src/overlay.rs` | on-screen level overlay |
| `src/monitor.rs` | display enumeration and dxva2 DDC/CI access |
| `src/night_mode.rs` | manual desktop warmth filter (Magnification API color matrix) |
| `src/worker.rs` | DDC worker thread and event queue |
| `src/config.rs` | settings, INI persistence, hotkey model, autostart |
| `src/cli.rs` | CLI parser, reply protocol, help text |
| `src/theme.rs` | palettes, fonts, GDI helpers, DWM polish |
| `src/win.rs` | shared Win32/text helpers |
| `scripts/measure-memory.ps1` | aggregate process memory/CPU measurement |
| `scripts/smoke-test.ps1` | safe smoke test (restores brightness; closes only windows it opened) |
| `AGENTS.md` | repository guide for coding agents |
| `docs/` | detailed architecture, night mode, UI, and hardware testing docs |

## Test scripts

```powershell
# Measure original Twinkle Tray (run with it open)
.\scripts\measure-memory.ps1 -ProcessName "Twinkle Tray" -Label "Twinkle Tray (original)" -Seconds 5

# Measure Twinkle Lite idle
.\scripts\measure-memory.ps1 -ProcessName "twinkle-lite" -Label "Twinkle Lite idle" -Seconds 30

# End-to-end smoke test against the release build (starts/quits the app if needed)
.\scripts\smoke-test.ps1
```
