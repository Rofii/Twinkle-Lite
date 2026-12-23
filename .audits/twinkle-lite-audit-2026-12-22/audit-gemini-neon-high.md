# Twinkle Lite Project Audit

- **Date:** 2026-12-22
- **Scope:** Full source code (`src/*.rs`, `build.rs`, `Cargo.toml`, `resources.rc`, `assets/app.manifest`, `tools/make_icon.py`), PowerShell scripts (`scripts/*.ps1`), documentation (`AGENTS.md`, `README.md`), and live build/unit/hardware testing.
- **Auditor:** Antigravity — Gemini Neon, High thinking

---

## 1. Executive Summary

Twinkle Lite succeeds remarkably well at its primary engineering goal: a tiny, self-contained, zero-idle-CPU native Windows DDC/CI tray utility (~6,793 lines of Rust across 11 modules, 354 KiB release binary, **0.65 MB working set / 2.82 MB private bytes / 0% CPU** measured idle). The architecture is clean, panic-free in production code (zero `.unwrap()` calls outside unit tests; one `.expect()` when spawning the worker thread), and handles DDC/CI I/O properly off the UI thread.

However, the audit identified **2 high-severity issues** (a Rust/Win32 `&mut App` re-entrant aliasing soundness defect and GUI-subsystem CLI stdout suppression in interactive terminals), **7 medium-severity issues** (config overwrite on scan, `WM_COPYDATA` IPC path validation and argument-splitting bugs, missing `WM_DPICHANGED` handling, `QueryDisplayConfig` buffer-retry gap, and several flyout/Settings UI interaction bugs), **multiple low-severity edge cases**, and **6 concrete factual inaccuracies plus several omissions in `AGENTS.md`**.

| Severity | Code & Scripts | `AGENTS.md` / Docs | Total |
| --- | ---: | ---: | ---: |
| High | 2 | — | 2 |
| Medium | 7 | 4 | 11 |
| Low | 10 | 6 | 16 |
| **Total** | **19** | **10** | **29** |

---

## 2. Verification & Live Test Results

All checks were executed against the workspace repository (`twinkle-lite` v1.0.0). Hardware tests were run with all three monitors awake, and all display settings (`Brightness: 30`, `Contrast: 70`) and running processes (`0` remaining `twinkle-lite.exe` instances) were verified restored afterward.

### Build & Static Checks

| Check | Result | Notes |
| --- | --- | --- |
| `cargo check` | **PASS** (0 warnings) | Compiled cleanly (up-to-date cache). |
| `cargo test` | **PASS** (16/16 passed) | 2 in `monitor.rs`, 6 in `config.rs`, 8 in `cli.rs`. |
| `cargo build --release` | **PASS** (0 warnings) | Binary `target/release/twinkle-lite.exe` = 362,496 bytes (354.0 KiB). |
| `cargo clippy --all-targets` | **BLOCKED (env)** | Failed inside sandbox with `linker 'link.exe' not found` while building `build.rs`. |
| Codebase metrics | **Verified** | 6,793 lines across 11 `.rs` modules; 166 `unsafe` occurrences; 0 production `.unwrap()` calls; 0 `#[allow(dead_code)]`. |

### Live Runtime & Hardware Tests

| Test | Result | Observed Output / Notes |
| --- | --- | --- |
| `.\scripts\smoke-test.ps1` (sandboxed) | **FAIL (4/10)** | Read/UI/IPC passed; `SetMonitorBrightness` failed with `DDC/CI error 5` (`ERROR_ACCESS_DENIED`) due to sandbox restriction. |
| `.\scripts\smoke-test.ps1` (unsandboxed) | **PASS (10/10)** | `--List`, `--Set`, readback, `--Offset=5`, invalid args, Settings open/close, Flyout open/close, forwarded `--List`, and brightness restore (30) all passed. |
| Idle memory (`measure-memory.ps1`, 5 s) | **PASS** | 1 process, **0.65 MB working set**, **2.82 MB private**, 166 handles, 6 threads, **0.000 s CPU (0%)**. |
| Local CLI (no instance running, piped) | **PASS** | `--Version` (exit 0), `--Help` (exit 0), `--Quit` (exit 0), `--Bogus` (exit 1), `--List` (exit 1), `--All --Set=50` (exit 1), `--Overlay` (exit 1), `--Set=101 --All` (exit 1), `--Offset=±31` (exit 1). |
| Local CLI (no piping in PowerShell) | **DEFECT CONFIRMED** | GUI subsystem returns immediately without waiting, `$LASTEXITCODE` is empty, and output interleaves/vanishes in interactive terminals (see Finding C-2). |
| `--MonitorID=DISPLAY1 --Set=35` & `UID4357 --Offset=-5` | **PASS** | Both short-device exact match and stable-ID substring match worked; restored to 30. |
| Ambiguous `--MonitorID=DISPLAY` | **PASS** | Exit 1: `--MonitorID=DISPLAY matches 3 displays; use a longer ID.` |
| Empty-arg IPC (`--MonitorID "" --Set 30`) | **BUG REPRODUCED** | Exit 1 with wrong error `Unexpected argument: 30` instead of `--MonitorID needs a non-empty value.` (see Finding C-4). |
| Raw VCP (`--MonitorNum=2 --VCP=0x12:65` -> `70`) | **PASS** | Contrast updated to 65, confirmed via `--List`, and restored to 70. |
| `--Overlay` (`--MonitorNum=2 --Offset=0 --Overlay`) | **PASS** | `TwinkleLite.Overlay` window appeared and auto-destroyed within ~1.6 s. |
| Standalone `--Panel` | **UNDOCUMENTED** | Opened `TwinkleLite.Flyout` cleanly (`Parsed::Show`). |
| `--Quit` cleanup | **PASS** | `REMAINING_PROCS=0`; all 3 displays verified at brightness 30, contrast 70. |

---

## 3. Code Audit Findings

### High Severity

#### [C-1] Re-entrant `&mut App` Aliasing (Undefined Behavior) in Win32 Window Procedures
- **Locations:**
  - `src/app.rs:369` (`show_tray_menu` -> `SetForegroundWindow`), `src/app.rs:413` (`open_flyout` -> `SetForegroundWindow`), `src/app.rs:1107-1112` (`host_wndproc`)
  - `src/settings_ui.rs:460-482` (`present_settings` -> `ShowWindow`/`SetWindowPos`/`SetForegroundWindow`), `src/settings_ui.rs:1102` (`hotkey_wndproc` `WM_LBUTTONDOWN` -> `SetFocus`)
  - `src/flyout.rs:619-620` (`on_data_changed` -> `ReleaseCapture`), `src/flyout.rs:1211-1222` (`flyout_wndproc`)
  - `src/overlay.rs:103-132` (`overlay::show` -> `CreateWindowExW`/`ShowWindow`), `src/overlay.rs:298-348` (`overlay_wndproc`)
- **Details:** Every window procedure casts `GWLP_USERDATA` to `&mut App` whenever `!modal_active()`. To avoid overlapping `&mut App` references during synchronous Win32 callbacks, the codebase relies on manually wrapping synchronous Win32 calls in `with_modal(...)`. Several synchronous message-dispatching Win32 calls omit this guard while an outer `&mut App` is live on the stack:
  1. `present_settings()` calls `ShowWindow`, `SetWindowPos`, and `SetForegroundWindow` without `with_modal`, synchronously dispatching `WM_WINDOWPOSCHANGING`/`WM_ACTIVATE`/`WM_SETFOCUS` into `settings_wndproc` while `host_wndproc` or `flyout_wndproc` holds `&mut App`.
  2. `App::show_tray_menu()` calls `SetForegroundWindow(self.hwnd)` at line 369 without `with_modal`, synchronously firing `WM_ACTIVATE(WA_INACTIVE)` into `flyout_wndproc` (which constructs a second `&mut App` and calls `close_flyout(app)` while `show_tray_menu` holds `&mut self`).
  3. `App::open_flyout()` calls `SetForegroundWindow(state.hwnd)` at line 413 without `with_modal` when the flyout is already open.
  4. `hotkey_wndproc` holds `let app = &mut *app_ptr;` (line 1084) and calls `SetFocus(hwnd)` on `WM_LBUTTONDOWN` (line 1102) without `with_modal`; `SetFocus` synchronously dispatches `WM_KILLFOCUS` (calling `app.end_hotkey_capture(false)`) and `WM_SETFOCUS` back into `hotkey_wndproc` with an aliased `&mut App`.
  5. `flyout::on_data_changed()` calls `ReleaseCapture()` (line 620) without `with_modal`, synchronously firing `WM_CAPTURECHANGED` -> `flyout_wndproc` -> `finish_drag(app, hwnd)` while `handle_worker_event` holds `&mut App`.
  6. `overlay::show()` calls `CreateWindowExW` and `ShowWindow` without `with_modal`.
- **Related lifecycle bug:** In `src/flyout.rs:1211` and `src/overlay.rs:298`, `modal_active()` is checked *before* `WM_NCDESTROY` (unlike `src/settings_ui.rs:896`, which handles `WM_NCDESTROY` first). If Windows destroys the overlay or flyout while `modal_active()` is true, `WM_NCDESTROY` is skipped, leaking GDI `HFONT`s and leaving a dangling `HWND` in `app.overlay` / `app.flyout`.
- **Recommendation:** Replace raw `&mut *ptr` in wndprocs with `Rc<RefCell<App>>` (or a thread-local re-entrancy-safe wrapper using `RefCell::try_borrow_mut()`), and always handle `WM_NCDESTROY` before any re-entrancy guard. At minimum, wrap all synchronous Win32 APIs (`SetForegroundWindow`, `SetWindowPos`, `ShowWindow`, `SetFocus`, `ReleaseCapture`, `CreateWindowExW`) consistently and move `WM_NCDESTROY` above `modal_active()`.

#### [C-2] `#![windows_subsystem = "windows"]` Suppresses Interactive Console Output and Exit-Code Synchronization
- **Locations:** `src/main.rs:1`, `src/cli.rs:383-403`, `README.md:78-84`
- **Details:** Because the binary uses `#![windows_subsystem = "windows"]` and never attaches to a parent console (`AttachConsole(ATTACH_PARENT_PROCESS)`), running the documented CLI commands (`twinkle-lite.exe --List`, `--Help`, `--Version`) directly in an interactive PowerShell or `cmd.exe` terminal without piping/redirection produces **no output** (the `io::stdout()` / `io::stderr()` write errors are silently discarded with `let _ = ...`). In PowerShell, direct invocation also returns asynchronously without waiting for exit or setting `$LASTEXITCODE`. It only appears to work when stdout/stderr are redirected to pipes (as in `smoke-test.ps1`).
- **Recommendation:** Either ship a tiny console-subsystem `.com` wrapper (`twinkle-lite.com`, matching the classic Windows pattern used by VS Code / DevEnv), or call `AttachConsole(ATTACH_PARENT_PROCESS)` for CLI invocations (noting prompt caveats) and explicitly document piping (`| Out-String` / `cmd /c`) in `README.md`.

---

### Medium Severity

#### [C-3] `Event::ScanFinished` Unconditionally Overwrites Saved Per-Display Brightness in `settings.ini`
- **Locations:** `src/app.rs:853-866`, `src/worker.rs:178-184`
- **Details:** On every `Event::ScanFinished` (initial startup, `Refresh displays`, `WM_DISPLAYCHANGE`, power resume), `app.rs:859-866` overwrites `self.config.displays[id].brightness = Some(display.brightness)` for every detected display and calls `self.schedule_save()`.
  1. When `RestoreBrightness=0`, saved brightness values in `settings.ini` are overwritten with current hardware values 400 ms after launch (contradicting `README.md:166-167`).
  2. When `RestoreBrightness=1` and a monitor is asleep or briefly rejects DDC during resume, `worker.rs:181` silently ignores the error (`let _ = monitor.set_brightness_pct(target);`), leaving `monitor.brightness` at the old value, which `ScanFinished` then persists over the user's saved brightness.
  3. Even when nothing changed, `settings.ini` is rewritten to disk after every startup and display change.
- **Recommendation:** Only initialize `pref.brightness` during `ScanFinished` when `entry.brightness.is_none()` (first-time discovery), and only update saved brightness on explicit user/CLI/hotkey changes (`OpDone`) or successful restores. Only call `schedule_save()` when config actually changed.

#### [C-4] `WM_COPYDATA` IPC Accepts Arbitrary Reply File Paths and Corrupts Empty / Newline-Containing Arguments
- **Locations:** `src/cli.rs:307-312`, `src/app.rs:604-621`
- **Details:**
  1. **Unvalidated reply path (write-what-where):** `handle_copydata` constructs `let reply = PathBuf::from(reply_text);` directly from the IPC message without verifying that `reply` resides in `std::env::temp_dir()`, has no path traversal components, or matches the expected `twinkle-lite-*.reply` naming pattern. Any local process able to send `WM_COPYDATA` with magic `0x54574C54` can instruct Twinkle Lite to overwrite an arbitrary user-writable file with `OK\n...` or `ERR\n...`.
  2. **Newline serialization bug (reproduced live):** `forward_to_running` joins CLI args with `\n`, and `handle_copydata` splits on `\n` with `.filter(|part| !part.is_empty())`. Passing an empty argument (`twinkle-lite.exe --MonitorID "" --Set 30`) silently drops `""`, causing `--Set` to be consumed as the `--MonitorID` value and producing `error: Unexpected argument: 30`. Similarly, an argument containing `\n` injects additional CLI flags.
- **Recommendation:** Validate that `reply` has `parent() == Some(std::env::temp_dir())`, a simple filename starting with `twinkle-lite-` and ending with `.reply`, and no `..` components. Serialize arguments with NUL (`\0`) separators (impossible in Windows command-line arguments) or length prefixes without filtering empty strings.

#### [C-5] `PerMonitorV2` DPI Awareness Is Incomplete and Inconsistent Across Windows
- **Locations:** `assets/app.manifest:19-20`, `src/app.rs:160-167`, `src/win.rs:84-90`, `src/settings_ui.rs:347-353, 772-793, 1055`
- **Details:**
  - `WM_DPICHANGED` (`0x02E0`) is not handled anywhere in the codebase; `app.dpi` is queried once at startup via `GetDpiForSystem()` and never updated if display scaling changes or windows move across monitors with different DPIs.
  - `win::outer_size()` calls `AdjustWindowRectEx`, which uses system DPI rather than `AdjustWindowRectExForDpi`.
  - `settings_ui.rs` uses `app.dpi` for window/control layout and `SettingsFonts`, while `hotkey_wndproc` (`settings_ui.rs:1055`) uses `dpi_for_window(hwnd)` for its font, and `draw_hotkey_control` (`settings_ui.rs:772-793`) hardcodes unscaled pixel values (`radius = 6`, `thickness = 2`, `left = 11`, `right = w - 8`).
- **Recommendation:** Query `dpi_for_window` / `GetDpiForMonitor` when opening flyout/settings/overlay, handle `WM_DPICHANGED` on `Settings` (resizing and recreating fonts), use `AdjustWindowRectExForDpi`, and scale `draw_hotkey_control` dimensions with DPI.

#### [C-6] `QueryDisplayConfig` Missing `ERROR_INSUFFICIENT_BUFFER` Retry Loop
- **Locations:** `src/monitor.rs:280-333`
- **Details:** `display_config_map()` calls `GetDisplayConfigBufferSizes` followed by a single `QueryDisplayConfig` call. If display topology changes in between (precisely when `WM_DISPLAYCHANGE` triggers a rescan), `QueryDisplayConfig` returns `ERROR_INSUFFICIENT_BUFFER` (`122`), causing `display_config_map()` to return an empty map. Every display then falls back to non-stable `\\.\DISPLAYn` IDs, breaking saved brightness restore and polluting `settings.ini` with `[Display: \\.\DISPLAYn]` sections. Additionally, cloned displays sharing one GDI source name overwrite each other in the `HashMap`, and `MonitorHandle::open` only addresses `physical[0]` when `count > 1`.
- **Recommendation:** Loop on `ERROR_INSUFFICIENT_BUFFER` (bounded, e.g. up to 5 attempts) per Microsoft's `QueryDisplayConfig` documentation.

#### [C-7] Flyout Slider Drag Uses Debounce Instead of Throttle, and Stale `OpDone` Causes Visual Snap-Back
- **Locations:** `src/flyout.rs:768-778`, `src/flyout.rs:643-662`
- **Details:**
  1. In `update_drag()`, `SetTimer(hwnd, TIMER_DRAG_SEND, DRAG_SEND_MS, None)` is called on every `WM_MOUSEMOVE` where `drag.last_sent != Some(value)`. Because `SetTimer` with an active timer ID resets the 80 ms countdown, continuous mouse dragging suppresses all intermediate DDC updates until the user pauses for >= 80 ms or releases the mouse. Guarding with `if schedule_send && !state.drag_timer` turns it into a true 80 ms throttle for live feedback during drag.
  2. In `on_worker_done()`, any `Event::OpDone` received while `state.drag.is_none()` immediately clears `state.preview = None`. If the user clicks/drags and releases while an earlier worker command is still in flight, the first command's completion clears the preview for the newer command, snapping the slider backward until the second command finishes.
- **Recommendation:** Guard `SetTimer` with `!state.drag_timer` in `update_drag()`, and track an in-flight UI operation ID so `on_worker_done()` only clears `preview` when the latest UI request completes.

#### [C-8] Hotkey Capture Interaction Bugs in Settings (`Ctrl+Delete`/`Alt+Backspace` and Focused `Enter`)
- **Locations:** `src/settings_ui.rs:854-862`, `src/settings_ui.rs:1113-1133`, `src/main.rs:257-264`
- **Details:**
  1. `handle_capture_key()` checks `vk == VK_DELETE || vk == VK_BACK` *before* checking `read_modifiers()`. Pressing a modified shortcut like `Ctrl+Alt+Backspace` or `Ctrl+Shift+Delete` clears the hotkey to `Not set` instead of binding it.
  2. When a `HotkeyCtl` has keyboard focus (e.g. via `Tab`) and is *not* capturing, `WM_GETDLGCODE` falls through to `DefWindowProcW` (`0`). Consequently, `IsDialogMessageW` in `src/main.rs:260` intercepts `VK_RETURN` and invokes the default pushbutton (`ID_CLOSE`), closing Settings instead of letting `hotkey_wndproc` line 1126 start capture.
- **Recommendation:** Clear only when `read_modifiers() == 0` for `VK_DELETE`/`VK_BACK`; return `DLGC_WANTMESSAGE` (or handle `WM_GETDLGCODE` for `VK_RETURN`) when `HotkeyCtl` is focused so pressing `Enter` activates capture as intended.

#### [C-9] Settings Dialog `WM_CTLCOLORSTATIC` Assumes White `COLOR_WINDOW`
- **Locations:** `src/settings_ui.rs:943-948`
- **Details:** `WM_CTLCOLORSTATIC` sets text color to dark (`settings_text()`) and background to white (`settings_card()`), but returns `GetSysColorBrush(COLOR_WINDOW)`. Under Windows High Contrast themes where `COLOR_WINDOW` is black, checkboxes/trackbars render dark text on a black brush or clash with the hardcoded white card backgrounds.
- **Recommendation:** Cache a solid `HBRUSH` created from `theme::settings_card()` on `SettingsState` (deleted in `cleanup()`) instead of returning `GetSysColorBrush(COLOR_WINDOW)`.

---

### Low Severity & Edge Cases

#### [C-10] `--Quit` Leaves Queued `pending_cli` Callers Hanging for 15 Seconds, and `shutdown()` Blocks Through Queued Worker Ops
- **Locations:** `src/app.rs:663-666`, `src/app.rs:1059-1095`
- **Details:** If `--List` or an action is queued in `pending_cli` during a scan and `--Quit` arrives, the app exits without writing error replies to `pending_cli`, leaving those CLI processes spinning until their 15 s timeout. Similarly, `shutdown()` pushes `Command::Shutdown` behind any queued commands and blocks in `worker.join()`.
- **Recommendation:** Drain `pending_cli` with `Err("Twinkle Lite is exiting.")` in `request_exit()`/`shutdown()`, and add an `AtomicBool` shutdown flag checked by the worker between displays/commands.

#### [C-11] Concurrent `--List` Does Not Synchronize with In-Flight Worker Mutations
- **Locations:** `src/app.rs:667-674`
- **Details:** Once `scan_finished_once` is true, `--List` replies immediately from cached `self.displays`. If another CLI process's `--Set`/`--Offset`/`--VCP` is currently executing on the worker thread, `--List` returns stale values. (Sequential calls are unaffected.)

#### [C-12] `--VCP` Value Lacks 16-Bit Upper Bound and Drops `--Overlay` for Non-`0x10`/`0x12` Codes
- **Locations:** `src/cli.rs:174`, `src/worker.rs:397-409`, `src/overlay.rs:264-279`
- **Details:** `cli::parse` accepts any `u32` for `--VCP` values (e.g. `999999`), even though DDC/CI VCP values are 16-bit (`0..=0xFFFF`). Also, for VCP codes other than `0x10` (brightness) and `0x12` (contrast), `worker.rs:408` sets `overlay: None`, so `--VCP=0x60:15 --Overlay` displays no overlay despite `overlay.rs:264-279` implementing an `"Applied to the selected display."` fallback for `value: None`.

#### [C-13] `cli::help_text()` Hardcodes Version `"1.0.0"` and Omits `--Minimized`
- **Locations:** `src/cli.rs:352-381`
- **Details:** Line 354 hardcodes `"Twinkle Lite 1.0.0"` instead of using `env!("CARGO_PKG_VERSION")` (unlike `print_version()` at line 389 and `app.rs:649`). `--Minimized` is accepted by `cli::parse` and used by autostart, but omitted from `help_text()`.

#### [C-14] `Hotkey::parse` Accepts Out-of-Range `VK_0x...` Codes; `autostart::is_enabled()` Accepts Empty `REG_SZ` or Stale Path
- **Locations:** `src/config.rs:200-202`, `src/config.rs:428`
- **Details:**
  - `vk_from_name("VK_0x123456")` parses arbitrary `u32` values instead of restricting to valid Windows virtual-key codes (`0x01..=0xFE`, excluding mouse buttons `0x01..=0x06`).
  - `autostart::is_enabled()` checks `size > 0 && kind == REG_SZ`, which is `true` for an empty string `""` (`size == 2` for UTF-16 NUL) and remains `true` even if the executable was moved to a different path.

#### [C-15] No Retry When `Shell_NotifyIconW(NIM_ADD)` Fails During Early Windows Autostart Login
- **Locations:** `src/app.rs:302-312`
- **Details:** If Twinkle Lite starts via the `Run` key before Explorer finishes initializing the tray, `NIM_ADD` can fail with `self.tray_added = false` and no retry (unless `TaskbarCreated` is later broadcast).

#### [C-16] Rapid Hotkey Presses Are Not Coalesced in the Worker Queue
- **Locations:** `src/app.rs:584-596`, `src/worker.rs:117-151`
- **Details:** While `MOD_NOREPEAT` stops held-key repeat, fast manual taps queue separate `AdjustBrightness` commands on the unbounded channel, each performing synchronous DDC/CI writes across all displays. Draining/summing queued `AdjustBrightness` deltas in `run_worker` would keep rapid taps snappy.

#### [C-17] Minor Dead Code, Missing Notification Checks, and Code Organization Nits
- `src/main.rs:128-135`: `Ok(Parsed::Help)` and `Ok(Parsed::Version)` after mutex acquisition are unreachable because lines 68-82 already return on those variants.
- `src/main.rs:212-215`: Does not destroy `icon_small`/`icon_big` if host `CreateWindowExW` fails (unlike lines 182-192).
- `src/settings_ui.rs:970`: `WM_COMMAND` does not verify `HIWORD(wparam) == BN_CLICKED` (`0`).
- `src/settings_ui.rs:1031`: `if vk == VK_ESCAPE || vk == VK_RETURN || vk == VK_SPACE` immediately checks `if vk == VK_ESCAPE`, making the `VK_RETURN` and `VK_SPACE` branches no-ops.
- `src/worker.rs:14-15`: `HOTKEY_BRIGHTEN_ID` and `HOTKEY_DIM_ID` are defined in `worker.rs` despite only being used in `app.rs`.
- `src/flyout.rs:1241-1276`: `WM_SETCURSOR` and `WM_MOUSEMOVE` both call `hit_test()` -> `make_layout()`, allocating vectors and cloning display ID strings twice per pixel moved.
- `src/flyout.rs:266-283`: `compute_height()` has no upper bound / scrolling if many monitors or high DPI exceed the work area height.
- `src/config.rs:328-351`: `[General]` is matched case-insensitively while `[Display:]` and all INI keys are matched case-sensitively.

#### [C-18] `scripts/smoke-test.ps1` Can Fail to Restore Brightness if Step 2 Fails
- **Locations:** `scripts/smoke-test.ps1:102-123, 175-188`
- **Details:** If Step 2 (`select monitor`) fails, `$script:savedBrightness` stays `$null`. In PowerShell, `$null -le 50` evaluates to `$true`, so Step 3 still executes `--Set=55`, and then `finally` skips restoration because `$null -ne $script:savedBrightness` is `$false` (while still printing `PASS: restore brightness to `). Also, Step 3's label says `"--Set changes brightness and --List confirms it"` though `--List` is in Step 4, and `finally` does not wait for `--Quit` to exit.

#### [C-19] `scripts/measure-memory.ps1` Can Report Negative CPU Delta or Silent 0 MB When Processes Exit
- **Locations:** `scripts/measure-memory.ps1:17-28`
- **Details:** If one process in a multi-process target (such as original Twinkle Tray) exits during `-Seconds`, `$cpuBefore` includes it while `$cpuAfter` excludes it, producing a negative `CpuDeltaSec` / `CpuPctOneCore`. If all processes exit during `-Seconds`, the script silently reports `0 MB` instead of returning an error.

---

## 4. `AGENTS.md` (and `README.md`) Audit

### What `AGENTS.md` Gets Right
- **Project stats are accurate:** States ~6,800 lines across 11 modules (actual: 6,793 across 11), ~354 KB release binary (actual: 362,496 bytes = 354.0 KiB), 16/16 unit tests, 0 warnings, no `.git` / CI / installer.
- **Identifiers & runtime layout table (lines 67-79):** Every window class name, mutex name, config path, registry Run key/value, `WM_COPYDATA` magic (`0x54574C54`), step range (`1–25`), and default hotkeys match the code verbatim.
- **Architecture and invariants:** Accurately conveys the single-process, event-driven, non-blocking UI / blocking DDC worker design, on-demand UI windows, and hardware restoration rules.

### Factual Inaccuracies in `AGENTS.md`

| # | Severity | Location | Claim in `AGENTS.md` | Actual Codebase Reality |
| --- | --- | --- | --- | --- |
| A-1 | **Medium** | `AGENTS.md:111` | Host wndproc handles *"theme/DPI changes, timers, and shutdown."* | **False for DPI:** `WM_DPICHANGED` is not handled anywhere in `app.rs` or any other module; `app.dpi` is fetched once via `GetDpiForSystem()` at startup and never updated. |
| A-2 | **Medium** | `AGENTS.md:191-192` | *"external/CLI changes refresh open UI via `on_data_changed`."* | **False:** External/CLI/hotkey updates arrive as `Event::OpDone` and refresh an open flyout via `flyout::on_worker_done(self, had_updates)` (`src/app.rs:902-904`), not `on_data_changed`. |
| A-3 | **Medium** | `AGENTS.md:199` | `src/settings_ui.rs`: *"It exposes `refresh_status`, `center_on_work_area`, etc."* | **False:** `center_on_work_area` is defined in `src/win.rs:92` (which `AGENTS.md:207` also lists), not `settings_ui.rs`. |
| A-4 | **Low** | `AGENTS.md:29` | *"`resources.rc`: icon ID `1` (`assets/twinkle.ico`) and manifest ID `24` (`assets/app.manifest`)."* | In `1 24 "assets/app.manifest"`, `1` is the resource ID (`CREATEPROCESS_MANIFEST_RESOURCE_ID`) and `24` is the resource **type** (`RT_MANIFEST`). |
| A-5 | **Low** | `AGENTS.md:99` | `src/main.rs`: *"Registers window classes, embeds icons, creates the hidden host window..."* | `build.rs` embeds icons at build time; `main.rs` *loads* the embedded icon (`LoadImageW`/`LoadIconW`) and initializes common controls (`InitCommonControlsEx`). |
| A-6 | **Low** | `AGENTS.md:118-120` | *"`trim_working_set_soon()` calls `SetProcessWorkingSetSize(-1, -1)` to return unused pages after closing UI or completing operations."* | It schedules `TIMER_TRIM` (500 ms) rather than calling immediately, and is invoked after `ScanFinished`, `close_flyout`, and `close_settings` — **not** after general `OpDone` operations. |

### Omissions, Guidance Gaps & Contract Drift

| # | Severity | Location | Issue |
| --- | --- | --- | --- |
| A-7 | **Medium** | `AGENTS.md:121-123` | **Under-documented soundness invariant:** Describes `with_modal` / `modal_active` only in terms of *"Native popup menus/message boxes"*. In reality, it is the sole guard preventing Rust `&mut App` aliasing UB during *any* synchronous Win32 call that dispatches messages (`CreateWindowExW`, `DestroyWindow`, `SetWindowPos`, `ShowWindow`, `SetForegroundWindow`, `SetCapture`, `ReleaseCapture`, `SetFocus`). Coding agents following `AGENTS.md` as written can easily introduce UB when adding Win32 calls. |
| A-8 | **Low** | `AGENTS.md:91, 95-96, 109-111, 153-154` | **Minor behavioral omissions:** Doesn't note that `--Help --Bogus` fails parse and falls through to mutex/IPC; omits standalone `--Panel` (parsed as `Parsed::Show`); omits `short_device()` exact matching in `--MonitorID`; omits `TaskbarCreated`, `WM_QUERYENDSESSION`, and `WM_ENDSESSION` in the `app.rs` message summary. |
| A-9 | **Low** | `AGENTS.md:200-205` | **Theme scope omission:** Doesn't mention that `settings_ui.rs` is hardcoded light-only and `overlay.rs` is hardcoded dark-only (only `flyout.rs` follows `AppsUseLightTheme`). |
| A-10 | **Low** | `AGENTS.md:236-244, 248-257` & `README.md` | **Contract drift & portability:** (1) `--Minimized` is missing from `cli::help_text()` and `README.md`'s CLI table; (2) `README.md:166-167`'s `RestoreBrightness=0` claim conflicts with `app.rs:859-866` overwriting `settings.ini` on `ScanFinished`; (3) `README.md:79-83` doesn't note GUI-subsystem stdout silence in interactive consoles; (4) `AGENTS.md:248-257` embeds personal hardware UIDs (`UID4355`, `UID4357`, `UID12355`) and desk baselines, which are helpful locally but non-portable if the repository is shared. |

---

## 5. Prioritized Remediation Roadmap

### P0 — Fix Soundness, Data Preservation & Security
1. **Eliminate `&mut App` re-entrancy UB (`C-1`):** Refactor wndproc state access to `RefCell<App>` (or wrap all remaining synchronous Win32 calls consistently in `with_modal`) and move `WM_NCDESTROY` handling above `modal_active()` in `flyout.rs` and `overlay.rs`.
2. **Stop `ScanFinished` from clobbering saved brightness (`C-3`):** Only populate `pref.brightness` on first-time display discovery or successful user/CLI/hotkey updates, and avoid unconditional disk writes on every scan.
3. **Harden `WM_COPYDATA` IPC (`C-4`):** Restrict reply paths to `%TEMP%\twinkle-lite-*.reply` and switch argument framing from `\n` (with empty filtering) to `\0`-delimited or length-prefixed encoding.

### P1 — Fix User-Facing Functional & UI Bugs
4. **Fix interactive CLI output (`C-2`):** Provide a console `.com` shim or console attachment strategy, and sync `cli::help_text()` / `README.md` (`C-13`).
5. **Fix flyout drag throttle & preview snap-back (`C-7`):** Gate `SetTimer` with `!state.drag_timer` and track operation sequence numbers for preview clearing.
6. **Fix Settings hotkey capture & High Contrast brush (`C-8`, `C-9`):** Require `mods == 0` for `Delete`/`Backspace` clearing, let focused `HotkeyCtl` receive `VK_RETURN`, and cache a solid brush for `WM_CTLCOLORSTATIC`.
7. **Retry `QueryDisplayConfig` on `ERROR_INSUFFICIENT_BUFFER` (`C-6`)** and **implement real `WM_DPICHANGED` / `AdjustWindowRectExForDpi` handling (`C-5`)**.

### P2 — Cleanup, Scripts & Docs
8. **Update `AGENTS.md` (`A-1`–`A-10`):** Correct the 6 factual inaccuracies (`WM_DPICHANGED`, `on_worker_done`, `center_on_work_area`, `RT_MANIFEST`, icon loading, `trim_working_set_soon`), document the `&mut App` re-entrancy invariant explicitly, and sync CLI contracts with `README.md`.
9. **Fix script edge cases (`C-18`, `C-19`)** and remaining low-severity items (`C-10`–`C-17`).
