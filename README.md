# Twinkle Lite

![Platform](https://img.shields.io/badge/platform-Windows%2010%2F11%20x64-0078D6?style=flat-square&logo=windows&logoColor=white)
![Rust](https://img.shields.io/badge/rust-2021-DEA584?style=flat-square&logo=rust&logoColor=white)
![Binary size](https://img.shields.io/badge/binary-~420%20KB-2ea44f?style=flat-square)
![Idle memory](https://img.shields.io/badge/idle%20RAM-0.29%20MB%20WS-2ea44f?style=flat-square)
![License](https://img.shields.io/badge/license-MIT-blue?style=flat-square)

A tiny, native Windows 10/11 x64 tray app for DDC/CI monitor brightness,
contrast, and manual desktop-wide night mode warmth — built as a low-memory
replacement for Twinkle Tray.

Single Rust/raw-Win32 process. No web view, no GUI toolkit, no idle polling, no
network calls or telemetry. Available as a standard Windows installer or a
portable single `.exe`.

| Metric | Twinkle Lite (idle) | Twinkle Tray (original) | Difference |
| --- | ---: | ---: | --- |
| Processes | 1 | 4 | **4× fewer** |
| Working set | **0.29 MB** | 360.28 MB | **>99% less** |
| Private bytes | **2.73 MB** | 308.95 MB | **>99% less** |
| Idle CPU | **0.000 s / 30 s** | 0.016 s / 5 s | **0% idle** |
| Release binary | **~420 KB** | — | Single `.exe` |

> `cargo test`: 40/40 pass · Release build: 0 warnings · Night mode active: 3.98 MB WS / 3.02 MB private (0% idle CPU)

---

## Features

- **System tray**: left-click toggles the panel; right-click opens a native menu
  (`Brightness controls`, `Settings...`, `Night mode`, `Turn off displays`,
  `Refresh displays`, `Start with Windows`, `Exit`).
- **Custom panel**: `Brightness` and `Contrast` tabs, an `All displays` slider,
  per-monitor sliders, an always-visible **Night mode** toggle + live Kelvin
  slider (`2500–6250 K` in `250 K` steps), and Refresh. `Esc` or clicking
  outside closes it.
- **Global hotkeys & overlay**: defaults to `Ctrl+Alt+Up` (brighten) and
  `Ctrl+Alt+Down` (dim) with configurable step (`1–25`) and an optional
  on-screen overlay. Rapid presses, such as from a dial, are combined into one
  change once they pause for 100 ms. Also optional: `Turn off displays` (`SC_MONITORPOWER`) and
  three night-mode shortcuts (all unassigned by default).
- **Manual desktop-wide night mode**: `2500–6500 K` (`250 K` steps) via the
  Windows Magnification API color matrix — loaded on demand, unloaded when off,
  and turned back on at launch if you left it on.
- **Native light/dark Settings**: follows Windows `AppsUseLightTheme` (including
  dark titlebar and custom-drawn controls) across both the panel and Settings.
  Supports rebinding all 6 shortcuts (`Esc` cancels, `Delete`/`Backspace`
  alone clears), `Reset defaults`, and non-crashing inline error reporting.
- **Per-display persistence**: saves brightness keyed by stable monitor device
  ID and optionally restores it on launch/reconnect.
- **CLI**: Twinkle Tray-style command-line flags forwarded to the running
  single instance.

---

## Installation

Download the latest release from [GitHub Releases](https://github.com/Rofii/Twinkle-Lite/releases):

- **Windows Installer (`TwinkleLite-Setup-<version>-x64.exe`) — Recommended**:
  - Defaults to a per-user install (`%LOCALAPPDATA%\Programs\Twinkle Lite`) with
    no administrator prompt, or optionally installs for all users
    (`Program Files\Twinkle Lite`).
  - Creates a Start Menu shortcut, registers `App Paths` (`Win+R` →
    `twinkle-lite`), and offers optional **Start with Windows**, Desktop
    shortcut, and CLI `PATH` integration.
  - Cleanly stops any running instance during upgrades/uninstalls (restoring
    night mode). Upgrades keep your current **Start with Windows** choice, and
    uninstall removes the startup entry of the installed copy.
- **Portable (`TwinkleLite-Portable-<version>-x64.zip`)**:
  - Extract `twinkle-lite.exe` anywhere and run it directly — no installation
    required.

### Checksums & SmartScreen

Every release includes `SHA256SUMS.txt`. You can verify a download in PowerShell:

```powershell
Get-FileHash .\TwinkleLite-Setup-1.0.2-x64.exe -Algorithm SHA256
```

> **Windows SmartScreen:** Release binaries are currently unsigned, so Windows
> SmartScreen may display *"Windows protected your PC"* on first launch until a
> release builds reputation. Click **More info → Run anyway** after verifying the
> SHA-256 hash if you wish to proceed, or build from source below.

---

## Build & Run

**Requirements:** Windows 10/11 x64, Rust stable toolchain, MSVC linker.

```powershell
cargo test
cargo build --release
.\target\release\twinkle-lite.exe
```

- Start with no arguments (or `--minimized`) to run in the tray; use `--Show`
  to open the panel or `--Settings` to open Settings.
- Enable **Start with Windows** in Settings to register
  `HKCU\Software\Microsoft\Windows\CurrentVersion\Run\TwinkleLite` →
  `"<exe path>" --minimized`. The option also follows the switch in Windows
  **Settings > Apps > Startup**: it shows as off if Windows has Twinkle Lite
  switched off, and turning it on switches it back on there too.

---

## Night Mode

One manual warmth control across all connected displays — no schedules, location
access, ambient sensing, or background polling. Control it from the panel
(toggle + live Kelvin slider), the tray menu, Settings (`Turn on/off night mode`
+ Color temperature slider), or optional global shortcuts (unassigned by
default so upgrades never claim existing bindings):

| Action | Suggested shortcut | Behavior |
| --- | --- | --- |
| **Warmer** | `Ctrl+Alt+Left` | Lowers target by `250 K` (starts at `6250 K` from Off; clamps at `2500 K`) |
| **Cooler** | `Ctrl+Alt+Right` | Raises target by `250 K` (`6500 K` turns filter off; no-op when Off) |
| **Toggle night mode** | `Ctrl+Alt+N` | Toggles between Off and last warm target (default `4000 K`) |

- **Example**: toggle on (`4000 K`) → Warmer ×2 (`3500 K`) → toggle off → toggle
  on returns to `3500 K`. Reaching `6500 K` turns the filter off without
  overwriting the remembered warm target. Overlay shows `Night mode · 3500 K` or
  `Night mode off` (no `%`).
- **Approximate Kelvin**: applies a 5×5 Magnification color matrix derived from
  the unfiltered baseline. Monitor hardware white points, brightness, and
  contrast stay untouched; different panels may look slightly different at the
  same target. No independent per-monitor temperatures.
- **Other color filters**: reads the current Magnification matrix before writing
  and leaves any other Magnification filter untouched (reporting a conflict).
  Never disables Windows Night light or f.lux; running another gamma/ICC filter
  simultaneously can stack visually.
- **Recovery**: click **Turn off night mode** in Settings, reset defaults, or
  exit cleanly to restore the baseline matrix. On Windows 11, forced process
  termination also caused Windows to clear the Magnification effect back to
  identity.

---

## Command-Line Reference

Commands forward to the running instance. Flags are case-insensitive and accept
`--Flag=value` or `--Flag value`.

| Flag | Meaning |
| --- | --- |
| `--List` | List detected DDC/CI displays and values |
| `--MonitorNum=N` | Select display `N` (1-based, left-to-right) |
| `--MonitorID=TEXT` | Select display by case-insensitive substring of stable ID, or by exact device name (e.g. `DISPLAY1`) |
| `--All` | Select all displays |
| `--Set=0..100` | Set brightness percent |
| `--Offset=-30..30` | Adjust brightness by percent offset (outside `-30..30` rejected) |
| `--VCP=CODE:VALUE` | Raw DDC/CI VCP write (decimal or `0x` hex; code `1..255`, value `0..65535`) |
| `--Overlay` | Show overlay after changing |
| `--Panel` | Open brightness panel after changing |
| `--Show` | Open brightness panel |
| `--Settings` | Open Settings window |
| `--Minimized` | Start in the tray without opening a window |
| `--Quit` | Exit Twinkle Lite |
| `--Version` | Print version locally |
| `--Help` | Print help locally |

```powershell
twinkle-lite.exe --List
twinkle-lite.exe --MonitorNum=2 --Set=45
twinkle-lite.exe --All --Offset=-10 --Overlay
twinkle-lite.exe --MonitorID=UID4357 --Set=55
twinkle-lite.exe --MonitorNum=1 --VCP=0x12:60
```

- **Exit codes**: `0` on success (including `--Help`, `--Version`, and `--Quit`
  when not running); `1` on invalid/out-of-range arguments (including `--Bogus`
  on first launch), unknown/ambiguous monitors, or action commands when not
  running, or while its tray menu or a message box is open. Errors go to
  `stderr`.
- **PowerShell tip**: because this is a GUI subsystem binary, pipe output (e.g.
  `twinkle-lite.exe --List | Out-String`) to wait for completion and read
  `$LASTEXITCODE`.

---

## Settings & Data

- **Config**: `%APPDATA%\Twinkle Lite\settings.ini` (atomic save, tolerant of
  bad lines, per-display brightness keyed by stable monitor device path). If the
  file could not be read exactly, for example because it was saved as ANSI text,
  it is copied to `settings.ini.bak` before the next save.
- **Autostart**: `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` →
  `TwinkleLite`. The option shows as off if the value starts a different copy,
  or if Windows has the entry switched off under
  `HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run`;
  turning it on fixes both.
- **Single-instance mutex**: `Local\TwinkleLite.SingleInstance`

Default `settings.ini`:

```ini
[General]
Step=10
HotkeyBrighten=Ctrl+Alt+Up
HotkeyDim=Ctrl+Alt+Down
HotkeyMonitorsOff=
NightModeKelvin=4000
NightModeOn=0
HotkeyWarmer=
HotkeyCooler=
HotkeyNightMode=
RestoreBrightness=1
ShowOverlay=1
```

---

## Benchmarks & Verified Results

Tested on **Windows 11 x64** with **three LG UltraGear DDC/CI displays**
(restored to brightness 30, contrast 70 after testing).

### Memory & CPU

Measured with `scripts/measure-memory.ps1` on the release build. Original
Twinkle Tray had 4 processes at scripted measurement time (a 5th helper exited
earlier; prior peak was ~442.8 MB WS / 386.5 MB private, making the comparison
conservative).

| State | Procs | Working set | Private bytes | Handles | Threads | CPU |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| Twinkle Tray (original, idle) | 4 | 360.28 MB | 308.95 MB | 2738 | 131 | 0.016 s / 5 s (~0.32%) |
| Twinkle Lite idle (night mode off, 30 s) | 1 | **0.29 MB** | **2.73 MB** | 166 | 4 | 0.000 s / 30 s (0%) |
| Twinkle Lite night mode (4000 K, 10 s) | 1 | 3.98 MB | 3.02 MB | 178 | 6 | 0.000 s / 10 s (0%) |
| Twinkle Lite after night mode off + trim (5 s) | 1 | **0.20 MB** | **2.79 MB** | 166 | 6 | 0.000 s / 5 s (0%) |
| Twinkle Lite panel open | 1 | 6.55 MB | 3.51 MB | 214 | 5 | 0 / 2 s |
| Twinkle Lite Settings open | 1 | 5.72 MB | 3.51 MB | 214 | 5 | 0 / 2 s |
| Twinkle Lite closed, after trim | 1 | 1.09 MB | 3.51 MB | 214 | 5 | 0 / 2 s |

`Magnification.dll` loads on demand when night mode activates and unloads on
`MagUninitialize` when turned off, returning handles and working set to idle
baseline.

### Functional Verification

- **Unit tests (`cargo test`)**: 40/40 pass — hotkey parsing/formatting &
  bare-nav rejection, INI round-trip/tolerance/encodings/backup/legacy
  compatibility, autostart command matching & Windows startup switch, Settings layout fitting, DDC
  percentage scaling, brightness hotkey burst combining, CLI parsing & `--Offset` bounds, night-mode Kelvin
  bounds/rounding, matrix invariants, zero-drift cycles, `set_kelvin`, and
  fake-backend conflict/takeover/external-clear/failed-write/retryable-restore.
- **Night mode (live Win11 desktop)**: verified `MagInitialize`, get/set color
  effect with exact readback (`maxDiff = 0`), baseline restore, dynamic
  `Magnification.dll` load/unload, forced-termination auto-clear, full
  Toggle/Warmer/Cooler/clamp/off sequence, overlay text (`Night mode · 3500 K`,
  suppressed when `ShowOverlay=0`), Settings toggle & Reset defaults, 6-action
  duplicate rejection, close-during-capture, `WM_DISPLAYCHANGE` /
  `WM_POWERBROADCAST` recheck, external filter conflict preservation, `--Quit`
  restore, relaunch-off, and untouched DDC brightness/contrast.
- **CLI & single instance**: verified all flags (`--List`, `--Set`, `--Offset`
  ±30 allowed / ±31 rejected, `--All`, `--MonitorID` substring/ambiguous,
  `--VCP` brightness/contrast, `--Overlay`, `--Panel`, `--Version`, `--Help`,
  `--Quit`, `--Show`, `--Settings`, first-launch `--Bogus` exit 1), confirmed
  hardware values via a separate read-only dxva2 probe, and verified second
  instance opens panel and exits in ~37 ms.
- **Panel, Settings & tray**: verified via screenshots and live input — 3
  displays left-to-right, tabs/sliders, CLI live sync, Refresh, Esc/outside
  close, gear → Settings; step slider (mouse + keyboard), checkboxes, exact Run
  key toggle, hotkey capture (`Ctrl+Alt+Shift+F9`/`F10`, duplicate/bare-key
  rejection, Esc cancel, Delete clear, Reset defaults, close-while-capturing
  restore); `NOTIFYICON_VERSION_4` left-click toggle and right-click menu.
- **Global hotkeys & launch restore**: verified injected default and custom
  hotkeys (including `Step=15` and post-restart persistence) with overlay, plus
  `RestoreBrightness=1` (restored 45 → 50) and `RestoreBrightness=0` (left
  hardware at 30 while config held 37).
- **Stability & smoke test**: 40 panel cycles + 10 Settings cycles + 5
  `WM_DISPLAYCHANGE` rescans with zero failures (handles 216→216, GDI 25→25,
  USER 18→18, private 3.57→3.58 MB). `scripts/smoke-test.ps1` passed 10/10
  checks without closing pre-opened windows.

### Notes & Limits

- **Asleep displays**: Windows DDC/CI fails with `0xC0262583`
  (`ERROR_GRAPHICS_I2C_ERROR_RECEIVING_DATA`) or error `31`; the app reports
  the error without crashing. Wake displays with real input before hardware
  tests.
- **Auto-hide taskbar**: the panel positions against the primary work area and
  may shift slightly while an auto-hide taskbar is visible (repositions on next
  refresh/data event).
- **Not verified end-to-end**: physical tray-icon mouse click, physical monitor
  unplug/reconnect, real OS suspend/resume, HDR displays, full-screen exclusive
  games, light-theme visual rendering, and UIA accessibility.
- **Out of scope for v1**: schedules, per-app profiles, monitor rename/reorder
  UI, gamma dimming, localization, code signing, auto-update, and UIA
  accessibility peers.

---

## Project Layout & Scripts

| Path | Purpose |
| --- | --- |
| `src/main.rs` | Entry point, single-instance mutex, CLI dispatch, message loop |
| `src/app.rs` | Host window, tray icon/menu, hotkeys, worker events, CLI handling |
| `src/flyout.rs` | Custom-drawn brightness/contrast/night-mode panel |
| `src/settings_ui.rs` | Native Settings window and hotkey capture controls |
| `src/overlay.rs` | On-screen level and night-mode overlay |
| `src/monitor.rs` | Display enumeration and dxva2 DDC/CI access |
| `src/night_mode.rs` | Manual desktop warmth filter (Magnification API color matrix) |
| `src/worker.rs` | DDC worker thread and event queue |
| `src/config.rs` | Settings, INI persistence, hotkey model, autostart |
| `src/cli.rs` | CLI parser, reply protocol, help text |
| `src/theme.rs` | Palettes, fonts, GDI helpers, DWM polish |
| `src/win.rs` | Shared Win32/text/DPI helpers |
| `scripts/measure-memory.ps1` | Aggregate process memory/CPU measurement |
| `scripts/package-release.ps1` | Build installer, portable ZIP, `SHA256SUMS.txt`, and WinGet/Scoop manifests |
| `scripts/smoke-test.ps1` | Safe smoke test (restores brightness; closes only windows it opened) |
| `packaging/innosetup/` | Inno Setup 6 installer definition (`twinkle-lite.iss`) |
| `packaging/winget/` | WinGet manifest templates (`Rofii.TwinkleLite*.yaml`) |
| `packaging/scoop/` | Scoop manifest template (`twinkle-lite.json`) |
| `.github/workflows/` | GitHub Actions CI (`ci.yml`) and Draft Release (`release.yml`) |
| `AGENTS.md` | Repository guide for coding agents |
| `docs/` | Detailed architecture, night mode, UI, hardware testing, and releasing docs |

```powershell
# Measure original Twinkle Tray (run with it open)
.\scripts\measure-memory.ps1 -ProcessName "Twinkle Tray" -Label "Twinkle Tray (original)" -Seconds 5

# Measure Twinkle Lite idle
.\scripts\measure-memory.ps1 -ProcessName "twinkle-lite" -Label "Twinkle Lite idle" -Seconds 30

# End-to-end smoke test against the release build (starts/quits the app if needed)
.\scripts\smoke-test.ps1
```
