# UI Modules

Reference for `flyout.rs`, `settings_ui.rs`, `overlay.rs`, `theme.rs`, and
`win.rs`. All UI windows are created on demand and destroyed on close.

## `src/flyout.rs`

- Custom GDI popup (`TwinkleLite.Flyout`) with `Brightness` / `Contrast` tabs,
  an `All displays` slider, one slider per detected display, an always-visible
  `Night mode` section (pill On/Off toggle switch, status/Kelvin readout, and
  live `2500–6250 K` slider in `250 K` steps that activates night mode on
  drag/click), Refresh button, Esc close, outside-click close, and a gear
  button that opens Settings.
- Brightness/contrast slider drags send worker commands; results of
  any worker command (panel, hotkey, CLI) refresh open UI via `on_worker_done`,
  scans and tab changes via `on_data_changed`, external night mode changes via
  `on_night_mode_changed`, and theme changes via `on_theme_changed`.
- A drag sends at most one value every 80 ms. Slider commands are numbered
  (`Source::Ui(n)`); the preview stays until the newest one finishes.

## `src/settings_ui.rs`

- Dark/light-themed top-level Settings window (`TwinkleLite.Settings`)
  following Windows `AppsUseLightTheme`, with DWM dark titlebar via
  `apply_popup_dwm` and app icon, using a 3-card layout (Display controls,
  Night mode, Behavior). `SettingsFit` uses one column when it fits the work
  area, otherwise two columns, and shrinks the content only if neither fits. On
  `WM_DPICHANGED` the window is fitted again (after the drag ends if it is being
  moved).
- Interactive controls are custom/owner-drawn to match the active theme:
  - Custom `TwinkleLite.Slider` controls (mouse + keyboard arrows / `Home` /
    `End` / `PageUp` / `PageDown`) for brightness step (`1–25`) and night mode
    color temperature (`2500–6250 K` in `250 K` steps; updates live when active
    or updates saved `NightModeKelvin` when off).
  - Six rebindable `TwinkleLite.Hotkey` capture controls mapped via
    `HotkeyAction` with cross-action duplicate checking. Capture shows
    `"Press keys..."` and errors in red; `Esc` cancels, `Delete`/`Backspace`
    without a modifier clears. `Enter`, `Space`, or a click starts capture.
  - Night mode status text and an owner-drawn toggle button (`Turn on night
    mode` when off; `Turn off night mode` when active or restore failed).
  - Owner-drawn checkboxes for Restore brightness, Show overlay, and Start with
    Windows (with cached autostart state).
  - Owner-drawn `Reset defaults` (also turns night mode off) and accent `Close`
    (`DM_GETDEFID` default).
- Closing the window or titlebar X while capturing must restore global hotkey
  registration (`App::close_settings` / `end_hotkey_capture`). Settings raises
  itself above other windows when opened from the background.
- Exposes `refresh_status`, `sync_controls`, `on_theme_changed`, and
  `present_settings`.

## `src/overlay.rs`

- Layered, topmost, click-through, no-activate popup (`TwinkleLite.Overlay`)
  showing either a DDC/CI level bar (`OverlayContent::Level` via `show`),
  text-only night mode status (`OverlayContent::Text` via `show_text`, e.g.
  `Night mode · 3500 K` / `Night mode off` without a percentage), or errors for
  about 1.3 s; destroys itself on its hide timer.

## `src/theme.rs` and `src/win.rs`

- `theme.rs`: dark/light `Palette` (flyout/overlay) and `SettingsPalette`
  (Settings window and controls) selected from Windows `AppsUseLightTheme`, GDI
  drawing helpers (`fill_rect` via Win32 `FillRect`, `fill_round_rect`,
  `stroke_round_rect`, `draw_toggle_switch`, `draw_checkmark`, buffered paint),
  and DWM corner/dark-mode helpers. Use `scale(px, dpi)` for layout pixels
  (DPI is `PerMonitorV2`). Clean up all fonts, pens, and brushes to avoid GDI
  leaks.
- `win.rs`: shared conversion/DPI/layout helpers (`wide`, `from_wide`, `scale`,
  `primary_dpi`, `work_area`, `center_on_work_area`, `outer_size`, module instance) and
  message constants (`WM_TRAYICON`, `WM_WORKER_EVENT`). Keep helper signatures
  minimal and warning-free.
