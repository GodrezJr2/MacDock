# 2. Architecture Overview

## 2.1 Architectural style

MacDock is a **monolithic, single-process, event-driven desktop application** with a **layered, immediate-mode UI rendered on the CPU** and **GPU used only where it pays** (the genie animation). It is not MVC/MVVM in the web sense — there are no controllers tied to routes and no reactive data binding. The organizing principles are:

1. **Messages are queued, not handled inline.** Every `WndProc` (dock, menu bar, flyouts, widgets, genie overlay, snow, fan, switcher) converts the Win32 message into a domain event (`Ev` or a module-specific enum) and posts it to the owning thread's queue. The state machine runs only on the UI thread (`App::handle`). This eliminates re-entrancy bugs from synchronous Win32 callbacks (`UpdateLayeredWindow`, `ShowWindow`, `SetCapture`).
2. **A single paced render loop.** `main.rs` runs one loop. While `app.awake()` it drains messages, drains `EVENTS`, then draws every awake surface once and calls `DwmFlush()` to align to the compositor's refresh. When idle it blocks in `GetMessageW`.
3. **Workers as producers.** Anything that can block (capture, snapshot, icon extraction, WinRT, WMI, HID, HTTP, log reading) lives on a named worker thread and communicates results via `PostMessage(WM_*)` or shared `Mutex`/`Atomic` state with generation counters.
4. **Immediate-mode panels.** Menu-bar flyouts and Settings draw themselves every frame from current state and *register the hit rectangles they draw* (`Ui::hit`), so hit-testing can never drift from what is on screen.

> There is **no DI container, no ORM, no database, no RPC layer, no service mesh**. "Dependencies" are OS APIs and a small set of pure-Rust crates.

## 2.2 Layer responsibilities

| Layer | Modules | Responsibility |
| --- | --- | --- |
| **Composition / lifecycle** | `main.rs` | Process init, singleton mutex, DPI/COM/OLE init, taskbar hide, event queue + frame loop, fullscreen detection, shutdown. |
| **Shell / OS integration** | `shell.rs`, `display.rs`, `taskbar.rs`, `tray.rs`, `dropfiles.rs`, `sysctl.rs`, `power.rs`, `wireless.rs` | Enumerate apps/windows, extract icons, resolve AUMIDs/shortcuts, launch/activate, AppBar + taskbar, OLE drop, system toggles, battery/power, wireless batteries. |
| **Windowed UI (the "frontend")** | `dock.rs`, `menubar.rs`, `flyout.rs` + `fly_*.rs`, `widgets.rs`, `switcher.rs`, `spotlight.rs`, `apps.rs`, `launchpad.rs`, `fan.rs`, `snow.rs`, `dock_snow.rs`, `menu.rs` | The visible surfaces and their input/animation. |
| **Rendering / graphics** | `gfx.rs`, `genie_gpu.rs`, `tile.rs` | Layered surfaces, rounded rects, blurs, text masks, wallpaper/desktop capture, Liquid Glass lens, D3D genie, icon squircles. |
| **Animation** | `genie.rs`, `dock.rs` (magnification/bounce), `flyout.rs` (open/close), `dock_snow.rs`/`snow.rs`, `fan.rs`, `switcher.rs` | Genie minimize/restore, dock dynamics, panel transitions, seasonal effects. |
| **Data / integrations** | `config.rs`, `widget_cfg.rs`, `widget_data.rs`, `ai_usage.rs`, `claude_oauth.rs`, `update.rs`, `badges.rs`, `i18n.rs` | Persisted settings, widget layout/data, local log parsing, opt-in Anthropic usage, self-update, unread counts, translations. |
| **Input** | Low-level hooks in `switcher.rs`, `winkey.rs`, `genie.rs`; OLE in `dropfiles.rs`; window messages elsewhere | Keyboard/mouse hooks that must answer fast (their own threads). |
| **Reliability** | `hang.rs` | UI-thread hang watchdog + stack sampling to `hang.log`. |

## 2.3 Communication flow

### Event taxonomy

`main.rs` defines a single `enum Ev` (main.rs:65):

```text
Ev::Dock(hwnd, DockEv)      Ev::Genie(GenieEv)      Ev::Bar(BarEv)
Ev::Fly(isize, FlyEv)       Ev::Foreground(hwnd)    Ev::MinimizeStart(hwnd)
Ev::MoveSizeEnd(hwnd)       Ev::Settings(Change)    Ev::Spotlight
```

`push(Ev)` appends to a `thread_local! EVENTS` queue (main.rs:79-100). The loop drains it into `App::handle` (main.rs:482).

### The frame loop

```mermaid
sequenceDiagram
    participant Msg as Win32 message queue
    participant Loop as main loop
    participant App as App::handle
    participant Surface as Dock/Bar/Fly/Genie
    Loop->>Loop: if !awake -> GetMessageW (blocks)
    Loop->>Msg: PeekMessage
    Loop->>App: dispatch messages + drain EVENTS
    App->>Surface: state changes
    alt awake
        Loop->>Surface: frame() / anim_tick()
        Loop->>Loop: DwmFlush()  (pace to refresh)
    end
```

### Backpressure & coalescing

- The live-glass worker coalesces queued `Job`s to the newest (`backdrop.rs`), so a slow capture never builds a backlog.
- The switcher places at most one `WM_SW_FRAME` in flight (`FRAME_QUEUED`) and paces with its own `DwmFlush` thread.
- The fan self-paces with `PeekMessage` + `DwmFlush` (no timer), at most every 10 ms.
- Animation state uses generation counters (`MEDIA_GEN`, `WEATHER_GEN`, `backdrop_gen`, widget `SAVES`) so consumers redraw only on real change.

## 2.4 System boundaries

```mermaid
flowchart LR
    subgraph Process["macdock.exe (single process)"]
        UI[UI + workers]
    end
    Win32["Win32 / DWM / Shell / OLEDragDrop"]
    WinRT["WinRT: WGC, SMTC, NetworkInformation, Radio, WiFi, Bluetooth, AppModel"]
    Drivers["Battery IOCTL, EMI/RAPL, NVML, HID, \\\\.\\LCD"]
    Files["%APPDATA%\\MacDock (config/logs)"]
    Net["api.github.com / api.anthropic.com / open-meteo.com"]
    UI <--> Win32
    UI <--> WinRT
    UI <--> Drivers
    UI <--> Files
    UI <-->|"WinHTTP/TLS, opt-in"| Net
```

MacDock **never** injects DLLs, patches Explorer, or installs drivers. It coexists with Explorer (which still owns the desktop and the real taskbar) and only *reserves* AppBar strips and *hides* the taskbar window.

## 2.5 Dependency graph (internal, simplified)

```mermaid
flowchart TD
    main --> dock
    main --> menubar
    main --> genie
    main --> flyout
    main --> widgets
    main --> switcher
    main --> config
    main --> i18n
    main --> gfx
    main --> update
    main --> ai_usage
    main --> snow
    dock --> shell
    dock --> gfx
    dock --> menu
    dock --> tile
    dock --> badges
    dock --> taskbar
    dock --> backdrop
    dock --> fan
    dock --> dock_snow
    dock --> wireless
    dock --> config
    menubar --> shell
    menubar --> menu
    menubar --> taskbar
    menubar --> update
    menubar --> ai_usage
    menubar --> sysctl
    menubar --> gfx
    flyout --> gfx
    flyout --> menu
    fly_settings --> config
    fly_wifi --> sysctl
    fly_cc --> sysctl
    fly_battery --> power
    apps --> launchpad
    spotlight --> launchpad
    spotlight --> shell
    widgets --> widget_cfg
    widgets --> widget_data
    widgets --> gfx
    widget_data --> claude_oauth
    widget_data --> fly_cc
    genie --> genie_gpu
    genie --> gfx
    genie --> shell
    switcher --> shell
    switcher --> tile
    switcher --> gfx
    update --> claude_oauth
    ai_usage --> claude_oauth
    backdrop --> gfx
```

Key facts:
- `gfx.rs` and `shell.rs` are the most widely depended-on modules (rendering primitives and OS glue), i.e. the de-facto "core library". `config.rs` is the shared settings spine.
- `genie_gpu.rs` depends on `gfx::d3d()` for a **process-wide shared D3D11 device** (also used by the glass lens). Capture deliberately uses its own device so a stuck capture cannot freeze the UI (documented in `gfx.rs` and `backdrop.rs`).
- There are **no circular dependencies at the module level** in the Rust sense (the compiler forbids module cycles). Runtime coupling is bidirectional only via the global event queue (`push` / `EVENTS`), which is intentional and centralised.

## 2.6 Major components (summary)

| Component | Entry | Thread | Diagram of life |
| --- | --- | --- | --- |
| **Dock** | `dock::create_window` → `Dock::new/start` | UI | layered topmost window; 9 timers; renders only on change (`frame_key`) |
| **Menu bar** | `menubar::create_window` → `MenuBar::new/start` | UI | layered window reserved as top AppBar; 1 s tick |
| **Flyouts/Settings** | `flyout::Flyout::open` | UI (+ close-fade worker) | one window per open panel; immediate-mode content |
| **Widgets** | `widgets::start` | UI | bottom Z-order layered window; 5 s tick + worker notify |
| **Genie** | `genie::Genie::new/start` | UI + `mouse-hook` + `snapshot` + `genie-restore` threads | overlay window + shared D3D device |
| **Switcher** | `switcher::start` | switcher + hook + pacer + icon + glass threads | own window/hook; snaps to monitor under cursor |
| **Live glass** | `backdrop::Backdrop::new` | `glass-capture` + `capture-close` | mpsc jobs + Arc strips |
| **Snow** | `snow::set` | `snow` thread | own layered click-through window |
| **Fan** | `fan::start` | `fan` thread | own layered window; PrintWindow thumbnails |
| **AI usage** | `ai_usage::start` | `ai-usage` | tails JSONL logs, optional Anthropic call |
| **Update** | `update::start` | `update` worker | GitHub check + self-replace |
| **Wireless** | `wireless::want(true)` | `wireless` | polls HID/HID++/XInput/Bluetooth |
| **Hang watchdog** | `hang::watch` | `hang-watch` | pings UI thread, samples stack |

## 2.7 Request/refresh flow (representative)

The dock's periodic refresh (every 700 ms) is the closest thing to a "request" and shows the full loop:

```mermaid
sequenceDiagram
    participant T as TIMER_REFRESH (700ms)
    participant D as Dock::handle(Refresh)
    participant S as shell::Shell
    participant B as badges
    participant TB as taskbar
    participant F as frame_key/render
    T->>D: DockEv::Refresh
    D->>TB: keep_hidden()
    D->>S: app_windows() (who is running)
    D->>B: update_badges() (title/toast counts)
    D->>D: refresh() rebuild items
    D->>F: frame() -> frame_key; repaint only if changed
```

Nothing is pushed to the server; this is a purely local read-transform-render cycle.

## 2.8 Architectural decisions (why it is built this way)

| Decision | Rationale (from code/README) |
| --- | --- |
| Rewritten from C#/WPF to Rust/Win32 | Memory (320–379 MB → ~117 MB) and CPU (up to 19 % of a core → ~1 %) (README Performance). |
| Own glass via WGC rather than a blur API | Windows ignores window regions for layered windows, so accent blur showed a black square; WGC + tiny-skia lens reproduces macOS 26 Liquid Glass. |
| GPU genie | CPU mesh of a full-screen window is expensive; GPU keeps cost independent of window size. |
| Shared D3D device for genie + lens | ~30 MB less memory and ~20 fewer threads (CHANGELOG 0.3.0). |
| Capture on its own device + threads | Twice the capture API blocked forever and froze the dock (0.6.2/0.6.3); isolation is the fix. |
| Atomic config writes | A power cut mid-write once produced an empty config (0.5.0). |
| `hang.log` watchdog | Windows killed the app for "not responding" with no crash dump (0.6.1). |
| Immediate-mode flyouts | Hit-testing matches drawing by construction. |

See [14 — Technical Debt](./14-technical-debt.md) for where these trade-offs cost us.
