# Night Mode Architecture

Reference for `src/night_mode.rs` and its integration with `app.rs`,
`config.rs`, `flyout.rs`, `settings_ui.rs`, and `overlay.rs`.

## Structure and dynamic loading

- Pure state machine (`NightModeController<B: ColorBackend>`) plus a thin Win32
  adapter (`Win32ColorBackend`). Unit tests use `FakeBackend` and never touch
  the real desktop color matrix.
- `Win32ColorBackend` loads `Magnification.dll` dynamically via `LoadLibraryW` /
  `GetProcAddress` on demand and releases it with `MagUninitialize` +
  `FreeLibrary` whenever night mode turns off or loses ownership.
- **Invariant**: never statically link `Magnification.dll` functions into the
  IAT; idle startup memory must remain unaffected when night mode is off.

## Color matrix and Kelvin semantics

- Uses a documented 17-entry `KELVIN_GAIN_TABLE` (`2500–6500 K` in `250 K`
  steps, normalized to `[1.0, 1.0, 1.0]` at `6500 K`).
- Warm range is `2500–6250 K` (`6500 K` = off); default remembered target is
  `4000 K`.
- `NightModeOn` stores the user's last on/off choice (default off), and
  `App::restore_night_mode` turns night mode back on at launch. Exit cleanup, a
  filter cleared by Windows, and failed changes leave the saved choice alone.
- Every 5×5 `MAGCOLOREFFECT` matrix is derived directly from the original
  `baseline` (`matrix_from_baseline`), preserving alpha, black offset, and
  homogeneous coordinate `[4][4]`. Never multiply successive adjustments.

## Ownership, verification, and recovery

- Before every change or restore, reads the current desktop matrix and checks
  ownership against `last_applied` / `baseline` (`MATRIX_TOLERANCE = 1e-4`). If
  another app's Magnification color filter is active or took over, relinquishes
  control without overwriting it and reports the conflict.
- Verifies writes via readback before updating `active_kelvin` or persisting
  `NightModeKelvin`.
- Public operations: `warmer()`, `cooler()`, `toggle(saved_kelvin)`,
  `set_kelvin(kelvin)` (used by UI sliders; normalizes to `2500–6250 K` in
  `250 K` steps, activates if off, and returns `NoOp` if already at the target
  step), `turn_off()`, and `active_kelvin()`.
- Failed restores keep a retryable error (`restore_error`) visible in Settings
  so the user can retry via the `Turn off night mode` button.
- `recheck_ownership()` runs on `WM_DISPLAYCHANGE` and `WM_POWERBROADCAST`
  resume. If Windows cleared the effect, transitions to Off and releases the
  API so the next toggle restores the saved warm target. Never add a polling
  timer or a second worker thread.
- Shutdown paths (`App::request_exit`, `WM_ENDSESSION` with `wparam != 0`,
  `WM_DESTROY`, `App::shutdown`) all call `night_mode.shutdown_restore()`.
