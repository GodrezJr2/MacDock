# 4. Solution Structure

MacDock is a **single binary crate**. Everything lives in `src/`; there are no sub-crates, workspaces or shared libraries. This section maps every folder and module.

## 4.1 Repository layout

```text
MacDock/
├─ Cargo.toml            # crate manifest, features, release profile
├─ Cargo.lock            # 37 locked packages
├─ build.rs              # embeds DPI manifest + hand-built VERSIONINFO resource (GNU target)
├─ CHANGELOG.md          # per-release notes (source of GitHub release notes)
├─ README.md             # user-facing overview, install, config table, performance
├─ LICENSE               # MIT
├─ .github/workflows/release.yml   # tag → build → sign → release
├─ .gitea/workflows/     # mirror (see tools/mirror-release.sh)
├─ tools/
│   ├─ release-notes.ps1 # extracts a CHANGELOG section for release notes
│   └─ mirror-release.sh # copies a GitHub release to a Gitea instance
├─ tests/fixtures/icon-sizes.ico   # multi-size ICO for decoder tests
├─ docs/                 # screenshots + demo video (README assets)
├─ src/                  # all Rust source (44 files, ~27,150 lines)
└─ target/               # build output (git-ignored)
```

`src/` is a flat module directory (no nesting). `main.rs` declares all 44 modules (`main.rs:7-49`).

## 4.2 Entry points and startup flow

### Binary entry: `fn main` (`main.rs:759`)

```mermaid
sequenceDiagram
    participant M as main()
    participant OS as Windows
    M->>OS: --restore? -> taskbar::restore + exit
    M->>OS: install panic hook (panic.log, restore taskbar)
    M->>OS: acquire MacMutex "MacDock.Singleton" (retry for --restart)
    M->>OS: menubar::heal_login()
    M->>M: Config::load(); i18n::set; gfx::set_interface_font
    M->>OS: low-integrity warning if below medium IL
    M->>OS: SetProcessDpiAwarenessContext(PER_MONITOR_AWARE_V2), CoInitializeEx(STA), OleInitialize
    M->>OS: taskbar::hide() (if configured)
    M->>M: dock::create_window + dropfiles::register
    M->>M: Genie::new (if genie); MenuBar::new/start; ai_usage::start
    M->>M: App::new(Dock::new), apply_genie_timing, warm_backdrop if classic Launchpad
    M->>M: Dock::start; reconcile_displays; widgets::start; switcher::start; fan::start
    M->>M: winkey::set; snow::set; update::cleanup/start; hang::watch; Genie::start
    M->>OS: SetWinEventHook (FOREGROUND, MINIMIZESTART, MOVESIZEEND), RegisterHotKey(Alt+Space)
    M->>M: enter message/frame loop
    M->>OS: on quit: unhook, stop genie/bar/docks, restore taskbar, destroy window
    M->>OS: ReleaseMutex + TerminateProcess(0)  (avoid DLL-detach hang)
```

Notable startup behaviours (all in `main.rs`):
- **Singleton** via a named mutex `MacDock.Singleton`; for `--restart` it retries for up to 20 s while the old copy exits. Ownership (not name existence) is what counts, so a process stuck on shutdown does not block forever (WAIT_ABANDONED is accepted).
- **Panic hook** writes `%APPDATA%\MacDock\panic.log` with a backtrace and restores the taskbar/system animation (because the taskbar is hidden).
- **Low-integrity guard**: if the process runs below medium integrity (e.g. exe in a Low-Mandatory-Label folder) AppBars and `%APPDATA%` writes will fail; it shows a warning to move the exe.
- **Self-termination** at the end (`TerminateProcess`) instead of returning from `main`, to avoid a real-world hang in a graphics driver's `DLL_PROCESS_DETACH` (documented 25 Nov 2026).

### Command-line flags
| Flag | Effect |
| --- | --- |
| `--restore` | Restore taskbar + Windows minimize animation and exit (escape hatch if killed while taskbar hidden). |
| `--restart` | Start-time mutex retry loop (used by in-app Restart/Update). |
| `--settings` | Open the Settings window on launch. |

## 4.3 Module-by-module reference

Line counts are approximate for 0.7.2. "Thread" lists the threads the module *owns* (UI means it runs on the UI thread).

### Composition & infrastructure

| Module | Lines | Responsibility | Key items | Thread |
| --- | --- | --- | --- | --- |
| `main.rs` | 968 | Process lifecycle, event queue, frame loop, fullscreen detection, display reconciliation, settings fan-out, shutdown. | `Ev`, `push`, `EVENTS`, `App{handle,act,awake,on_settings,reconcile_displays}`, `foreground_fullscreen_rect`, `desktop_raised`, `main` | UI |
| `config.rs` | 501 | `%APPDATA%\MacDock\config.json` schema, defaults, validation/clamping, atomic save, unknown-key preservation, migration. | `Config`, `from_value/to_value`, `save`, `save_key`, `read_disk`, `TINTS`, `dock_tint_rgba` | caller |
| `display.rs` | 71 | Monitor geometry + per-monitor DPI. | `Display{read,primary,dimensions,bottom_strip,secondary,cursor_work_area}` | caller |
| `i18n.rs` | 828 | English/Indonesian/Simplified-Chinese strings + Windows-pattern clock format. | `Lang`, `LANGUAGES`, `t`, `set`, `fmt!`, `format_hm` | caller |
| `hang.rs` | 201 | UI-thread hang watchdog, stack sampling, breadcrumbs. | `mark`, `watch`, `report_threads`, `thread_samples` | `hang-watch` |
| `update.rs` | 233 | GitHub release check + checksum-verified self-update. | `check`, `available`, `install`, `sha256`, `cleanup`, `start` | `update` |

### Shell / OS integration

| Module | Lines | Responsibility | Key items | Thread |
| --- | --- | --- | --- | --- |
| `shell.rs` | 668 | Window→app identity, icons, shortcuts, launch/activate/minimize/close, clipboard, file dialog. | `Shell{app_windows,process_info,identity}`, `AppWindow`, `icon`, `link_target`, `shortcut_identity`, `launch`, `activate`, `profile_directory` | caller (often UI; launchpad worker for icons) |
| `taskbar.rs` | 165 | Hide/restore Explorer's taskbar; AppBar message validation. | `hide`, `keep_hidden`, `restore`, `appbar_message`, show-hook | UI |
| `tray.rs` | 384 | Temporary `Shell_TrayWnd` host for notification icons while the ^ flyout is open. | `start/stop`, `on_notify`, `broadcast`, `owns_window`, `send_mouse` | UI (one HWND) |
| `dropfiles.rs` | 182 | OLE `IDropTarget` for files onto dock icons / Trash. | `Target`, `register`, `open_with`, `recycle`, `effect_at`, `set_zones` | UI (STA) |
| `sysctl.rs` | 205 | Volume, brightness, Bluetooth radio, dark mode, Windows power mode. | `volume/set_volume`, `brightness/set_brightness`, `bluetooth/set_radio`, `dark/set_dark`, `power_mode/set_power_mode`, `POWER_MODES` | caller (workers for slow ones) |
| `power.rs` | 409 | Battery state + measured/estimated system power breakdown. | `Reading`, `BatteryDev`, `EnergyMeter`, `Nvml`, `PowerMeter{read,save}`, `rest` learning | caller (flyout worker) |
| `wireless.rs` | 959 | Wireless device batteries for the Batteries tile. | `Device`, `worker`, `xinput`, `standard_hid`, `logitech/hidpp`, `Eweadn`, `bluetooth`, `card` | `wireless` |

### The dock and its subsystems

| Module | Lines | Responsibility | Key items | Thread |
| --- | --- | --- | --- | --- |
| `dock.rs` | 2616 | The dock: item model, magnification, bounces, dots, badges, hover label, drag/drop, menus, auto-hide, AppBar, glass compositing. | `Dock` (~80 fields), `DockEv`, `Act`, `Item`, `frame`, `render`, `refresh`, `reserve`, `frame_key`, `appbar_data` | UI |
| `backdrop.rs` | 535 | Live per-window capture (WGC) for the glass; strips to the dock. | `Backdrop`, `Captures{start,read,update}`, `Shared`, worker/closer threads | `glass-capture`, `capture-close` |
| `dock_snow.rs` | 451 | Christmas snowdrift on the dock (plough/bank/spill/regrow model). | `Pile{brush,bank,spill,step,paths,draw}`, `Plate` | UI (driven by Dock::frame) |
| `snow.rs` | 267 | Menu-bar falling snow, click-through overlay. | `Snow`, `set`, `pause`, own window | `snow` |
| `fan.rs` | 736 | Window fan (hover an app with ≥2 windows → card thumbnails). | `Fan`, `Request`, `make_card`, `pose`, `click` → `WM_FAN_PICK` | `fan` |
| `tile.rs` | 181 | macOS squircle icon tiles + dominant-colour tint + drop shadow. | `make`, `squircle`, `dominant`, `fit` | caller |
| `badges.rs` | 128 | Unread badges from title `(N)` and Action Center toasts. | `from_title`, `toasts` (winsqlite3), `Seen` (seen.json) | `toasts` + UI |
| `menu.rs` | 368 | macOS-style modal popup menu with its own message loop. | `Entry`, `Anchor`, `popup`, `bar_popup`, `track`, `paint` | UI (nested loop) |

### Menu bar, flyouts, panels

| Module | Lines | Responsibility | Key items | Thread |
| --- | --- | --- | --- | --- |
| `menubar.rs` | 1430 | Top bar: logo menu, active app name, generic menus, status extras, clock, AppBar. | `MenuBar`, `BarEv`, `BarAct`, `Extra`, `on_foreground`, `run`, `menu_entries`, `render` | UI + `net-watch` |
| `flyout.rs` | 1257 | Immediate-mode panel/window framework + animated glass. | `Ui`, `Spot`, `Content` trait, `Flyout{open,handle,render}`, `render_panel/render_glass/render_stage` | UI + close-fade worker |
| `fly_settings.rs` | 954 | Settings window (all keys, live apply, restart banner, colour picker). | `Key` (36), `Change`, `apply`, `needs_restart`, `Settings`, `pane_groups` | UI |
| `fly_wifi.rs` | 543 | Wi-Fi extra: radio switch, scan list, join with password. | `WifiFly`, `reload`, `join`, `Content` | MTA workers via `spawn` |
| `fly_cc.rs` | 423 | Control Center: connectivity, dark mode, power mode, brightness/volume, now playing. | `ControlCenter`, `session`, `work`, `push_job` | MTA workers |
| `fly_battery.rs` | 261 | Battery/power-flow extra. | `BatteryFly`, `refresh`, `METER` | worker per refresh |
| `fly_ai.rs` | 380 | AI-usage extra (rates, limits, sessions). | `AiFly`, `provider`, `sessions`, `limit` | UI (reads `ai_usage`) |
| `fly_cal.rs` | 187 | Clock/calendar extra with Christmas countdown. | `CalFly` | UI |
| `fly_tray.rs` | 162 | The ^ extra: hosted notification icons grid. | `TrayFly`, `opened`→`tray::start` | UI |
| `fly_widgets.rs` | 543 | Edit Widgets panel. | `EditWidgets`, `apply`, `Content` | UI |

### All apps, search, widgets

| Module | Lines | Responsibility | Key items | Thread |
| --- | --- | --- | --- | --- |
| `launchpad.rs` | 842 | Installed-app catalog + classic full-screen Launchpad. | `CATALOG`, `App`, `enumerate`, `refresh`, `rank`, `Launchpad` | `launchpad` worker |
| `apps.rs` | 718 | macOS 26 Apps window (chips, recents, search). | `Apps`, `category`, `filter`, `recents` | UI (reads CATALOG) |
| `spotlight.rs` | 783 | Spotlight capsule: calculator, apps, settings pages, recent files, web. | `Spotlight`, `calc`, `filter`, `PAGES`, `Recent` | `recent`, `recent icons` |
| `widget_cfg.rs` | 324 | Widget layout model (kinds/sizes/grid/pack, persistence). | `KINDS`, `Size`, `Tile`, `WidgetCfg{from_config,pack,save}` | caller |
| `widgets.rs` | 1694 | Desktop-widget window + 12 tile renderers. | `Widgets`, `place`, `build_glass`, `render`, `draw_*`, `Act` | UI |
| `widget_data.rs` | 408 | Dynamic widget data: media, weather, notes, tasks. | `media_worker`, `fetch_weather`, `notes/tasks`, `WM_WIDGET_DATA` | `widget-media`, weather threads |

### Animation & GPU

| Module | Lines | Responsibility | Key items | Thread |
| --- | --- | --- | --- | --- |
| `genie.rs` | 1651 | Snapshot store + genie minimize/restore, CPU mesh fallback, hook arming. | `Genie`, `Snap`, `grab_windows`, `play_set`, `frame`, `mouse_proc` | UI + `mouse-hook`, `snapshot`, `genie-restore` |
| `genie_gpu.rs` | 343 | D3D11 + DirectComposition genie frame. | `Gpu{new,build,set_area,texture,draw_many}` | UI |
| `gfx.rs` | 1271 | Layered surfaces, rounded rects, blur, text, wallpaper/desktop capture, Liquid Glass lens, D3D device. | `Surface`, `rrect`, `blur`, `wallpaper`, `liquid_glass`, `text_ex`, `icon_pixmap`, `d3d`, `new_d3d` | caller |

### Switcher / hooks / AI usage

| Module | Lines | Responsibility | Key items | Thread |
| --- | --- | --- | --- | --- |
| `switcher.rs` | 904 | macOS Alt+Tab switcher. | `Switcher`, `kb_proc`, `start`, `hook_thread`, `pacer`, `icon_loader`, `build_glass` | switcher + `hook` + pacer + icon + glass |
| `winkey.rs` | 112 | Lone Win tap → Spotlight. | `set`, `step`, `kb_proc` | `hook` thread |
| `ai_usage.rs` | 806 | Claude Code / Codex usage from local logs (+ opt-in Anthropic limits). | `Summary`, `State{pass,read}`, `claude_line`, `codex_line`, `start` | `ai-usage` |
| `claude_oauth.rs` | 141 | Anthropic usage fetch + shared WinHTTP GET helpers. | `fetch`, `get`, `get_bytes`, `Window` | caller |

## 4.4 Naming and coding conventions

- **PascalCase types, snake_case functions/fields**; config JSON keys are **PascalCase** to match the legacy C# `Config.cs`.
- **DIPs vs px** are explicit: layout constants are DIPs multiplied by `dpi`/`scale` at draw time; physical rects come from `display.rs`.
- **Colours** passed to `gfx` are `(b, g, r, a)` because windows are premultiplied BGRA (documented in `gfx.rs`); `(r,g,b)` is used for text pixmaps.
- **Events are enums**; effects flow back to the app as `Act`/`BarAct`/`Cmd`.
- **Comments explain WHY** (history, bugs, hardware quirks) — a deliberate style that this documentation preserves.

## 4.5 Where to start reading

1. `main.rs` — process lifecycle and event loop.
2. `config.rs` — the settings spine.
3. `dock.rs` — the largest and most central surface.
4. `gfx.rs` — rendering primitives (needed to understand every surface).
5. `flyout.rs` — the panel framework used by all extras.
6. `shell.rs` — app/window identity, the data behind the dock.
