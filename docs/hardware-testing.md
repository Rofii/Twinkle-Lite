# Hardware Testing and Scope Limits

This workspace runs on the user's real Windows PC with three LG UltraGear
DDC/CI monitors. Hardware tests modify real monitor settings and can read/write
the user's config and registry.

## Machine setup and baselines

- **Restore baseline**: always save and restore brightness and contrast for
  every display you touch. Current baseline is all displays at brightness `30`
  and contrast `70`.
- **Current monitor layout** (query `--List` first; layout changes can reorder, and
  Windows can renumber `DISPLAYn`; the UIDs are stable):
  - `MonitorNum 1` = `\\.\DISPLAY1` (left portrait, `UID4355`)
  - `MonitorNum 2` = `\\.\DISPLAY2` (primary 2560×1440, `UID4357`)
  - `MonitorNum 3` = `\\.\DISPLAY5` (right portrait, `UID12355`)
- **Asleep monitors**: reject DDC calls with `0xC0262583` (decimal `3223725443`,
  `ERROR_GRAPHICS_I2C_ERROR_RECEIVING_DATA`) or error `31`. This is expected
  (Twinkle Lite reports the error without crashing). Send real mouse/keyboard
  input to wake displays before hardware checks.
- **Original Twinkle Tray**: may be running from the Microsoft Store (4–5
  processes). Never stop, modify, or reconfigure it; it is only a memory
  comparison target (`scripts/measure-memory.ps1 -ProcessName "Twinkle Tray"`).

## Scripts and safe test procedures

- `scripts/smoke-test.ps1` defaults to `-MonitorNum 2`, saves and restores that
  monitor's brightness, starts Twinkle Lite minimized if not running (and quits
  it afterward), and closes only Settings/Flyout windows it opened. If Settings
  or the flyout is already open at start, it skips UI open/close checks and
  leaves existing windows alone. Run with monitors awake.
- **Config, registry, and desktop color restoration**:
  - Back up `%APPDATA%\Twinkle Lite\settings.ini` before modifying it and
    restore it afterward (or restore defaults if none existed).
  - Ensure no `TwinkleLite` Run registry value is left behind unless it was
    already set.
  - Leave the desktop Magnification color matrix at identity.
  - Stop any Twinkle Lite instance you started. If an instance was already
    running before rebuilding `target/release/twinkle-lite.exe`, quit it cleanly
    with `--Quit`, rebuild, and relaunch it afterward.
  - Delete any temporary test scripts/helpers created in temp or scratch; never
    add probe projects or temp files to the repo.

## Known limits and out of scope for v1

- **Not verified end-to-end**: physical tray-icon mouse click, physical monitor
  unplug/reconnect/restore, real OS suspend/resume, HDR displays, full-screen
  exclusive games, light-theme visual rendering, and UI Automation
  accessibility.
- **Out of scope for v1** (do not build unless explicitly asked): schedules,
  sunset/location automation, independent per-monitor night mode temperatures,
  per-app profiles, monitor rename/reorder UI, gamma dimming, localization,
  MSIX packaging, code signing, auto-update, and UIA accessibility peers.
