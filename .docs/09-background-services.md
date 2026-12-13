# 9. Background Services & Threads

MacDock has **no service daemon, no scheduler/queue server, and no database-backed jobs**. Its background work is a set of **named OS threads** inside the single process, each doing one job and reporting back with `PostMessage(WM_*)` or shared statics. This section inventories them, their scheduling, retry and concurrency model.

## 9.1 Thread inventory

| Thread name | Owner | Started | Cadence / trigger | Reports back via |
| --- | --- | --- | --- | --- |
| *(main / UI)* | `main.rs` | process start | message loop + `DwmFlush` frame loop | — (owner) |
| `glass-capture` | `backdrop.rs` | `Backdrop::new` | jobs on plate move/window change | `WM_BACKDROP` |
| `capture-close` | `backdrop.rs` | worker start | per capture teardown | — |
| `mouse-hook` | `genie.rs` | `Genie::start` | `WH_MOUSE_LL` events | `WM_HOOK_DOWN/UP` |
| `snapshot` | `genie.rs` | per capture | 6 s timer / foreground / minimize | `WM_CAPTURED` |
| `genie-restore` | `genie.rs` | per restore | restore request | — |
| (persist) | `genie.rs` | per save | snapshot save | PNG on disk |
| `fan` | `fan.rs` | `fan::start` | open while hovering | `WM_FAN_PICK` |
| `snow` | `snow.rs` | first `snow::set(true)` | 15 fps timer while running | own window |
| switcher | `switcher.rs` | `switcher::start` | message loop | — |
| `hook` (switcher) | `switcher.rs` | switcher start | `WH_KEYBOARD_LL` | posts `WM_SW_*` |
| pacer | `switcher.rs` | first animation | `DwmFlush` per reframe | `WM_SW_FRAME` |
| icon-loader | `switcher.rs` | switcher start | mpsc requests | `WM_SW_ICON` |
| glass (short) | `switcher.rs` | per show | build glass | mpsc receiver |
| `hook` (winkey) | `winkey.rs` | first enable | `WH_KEYBOARD_LL` | `PostThreadMessage(WM_HOTKEY)` |
| `launchpad` | `launchpad.rs` | first open | enumerate + icons | `WM_FLY_DATA` |
| `recent` / `recent icons` | `spotlight.rs` | first Spotlight | list/load recents | mpsc + `WM_FLY_DATA` |
| `widget-media` | `widget_data.rs` | first Now-Playing tile | 2 s loop | `WM_WIDGET_DATA` |
| `widget-weather` | `widget_data.rs` | stale city | ≤30 min/city | `WM_WIDGET_DATA` |
| `ai-usage` | `ai_usage.rs` | `ai_usage::start` | 10 s (AC) / 30 s (battery) | generation polled by bar |
| `update` | `update.rs` | `update::start` | 20 s then every 6 h | `LATEST` + `WM_UPDATE_DONE` |
| `net-watch` | `menubar.rs` | `MenuBar::start` | 5 s | `NET` atomic |
| `wireless` | `wireless.rs` | first `want(true)` | 2 s loop; full read 60/120 s | generation + statics |
| `toasts` | `badges.rs` | each poll (3 s) | spawn when no job pending | `Arc<Mutex<…>>` |
| `hang-watch` / `hang-report` | `hang.rs` | `hang::watch` | 1 s ping; 2 s timeout | `hang.log` |
| `net-watch`/workers in flyouts | `fly_wifi.rs`, `fly_cc.rs`, `fly_battery.rs` | per open/action | MTA one-shot workers | `WM_FLY_DATA` |
| close-fade | `flyout.rs` | on close | stepped alpha | `WM_CLOSE` |
| `install` worker | `menubar.rs` | on update click | one-shot | `WM_UPDATE_DONE` |

> **Assumption**: a few threads (e.g. `launchpad`, `tray`, widget workers) are not joined at shutdown; process termination reclaims them.

## 9.2 Scheduling mechanisms

- **Win32 timers** (`SetTimer`) on the owning window: dock (9 timers), menu bar (1 s + one-shots), widgets (5 s), snow (66 ms while running), fan uses no timer.
- **Sleep loops** on workers: `ai_usage` (10/30 s), `wireless` (2 s + slow cadence), `net-watch` (5 s), `widget-media` (2 s).
- **One-shot threads/short jobs**: toasts (3 s), weather fetch, update install, genie restore.
- **Event-driven**: hooks (keyboard/mouse), WinEvent hooks (foreground/minimize/move, capture layout), timers for coalescing display changes.

## 9.3 Queues and coalescing

| Mechanism | Where | Behaviour |
| --- | --- | --- |
| `EVENTS: thread_local Vec<Ev>` | `main.rs` | All window procs push; UI drains. |
| mpsc `Job` channel | `backdrop.rs` | Worker coalesces queued jobs to newest. |
| `Shared.out Mutex` | `backdrop.rs` | UI `try_lock`s; misses a round rather than blocking. |
| `FRAME_QUEUED` atomic | `switcher.rs` | At most one frame message in flight. |
| `push_job` latest-value | `fly_cc.rs` | Slider drags apply only the newest value. |
| `reading` flag | `fly_battery.rs` | One refresh at a time. |
| `LOADING` atomic | `launchpad.rs` | Single-flight enumeration. |
| `WEATHER_BUSY` set | `widget_data.rs` | One fetch per city key. |
| `INSTALLING` atomic | `update.rs` | One install at a time. |

## 9.4 Retry & recovery strategies

- **Live glass**: stuck job (>3 s) → report + replace worker; `send` failure → replace + retry; max 3 restarts → wallpaper-only for the run. Every teardown on a dedicated closer thread.
- **Genie**: GPU failure → one retry-less CPU fallback (per device-loss); restore waits ≤0.6 s for windows then dissolves.
- **Switcher**: `TIMER_POLL` (50 ms) commits if Alt was released and the hook missed it; `GLASS_WAIT` (300 ms) falls back to plain glass.
- **Update**: download failure → reject (never install a partial/incorrect file); rollback rename attempt; old exe kept as `.update-old`.
- **Network**: no HTTP retries; callers pick cadence (weather 5 min after error, Claude 600 s after error).
- **Hang watchdog**: 2 s unanswered ping → log with 3 stack samples; also reports stuck capture threads.

## 9.5 Concurrency model & invariants

- **UI affinity**: all window creation, rendering and state mutation happen on the UI thread. Workers never touch UI objects; they publish immutable results (pixmaps in `Arc`, plain data) under a mutex and signal the UI.
- **COM apartments**: UI = STA (`CoInitializeEx(APARTMENTTHREADED)` + `OleInitialize`). Workers that use WinRT/WIC/capture use MTA (`COINIT_MULTITHREADED`). Launchpad/`update`/`widget` workers initialise COM themselves.
- **Synchronization primitives**: `Mutex` for result slots (often poison-tolerant via `unwrap_or_else(|e| e.into_inner())`), `AtomicBool/U32/Isize/U64` for flags and generations, `mpsc` channels for jobs, `thread_local RefCell` for per-thread state.
- **No long-held locks on the UI thread**: the notable exception is the launchpad `CATALOG` mutex read/copy.
- **Device isolation**: the genie/lens share one D3D device; live capture has its own device so a stuck capture cannot freeze the UI (a hard-won invariant from 0.6.2/0.6.3).

## 9.6 Pause / sleep behaviour

```mermaid
stateDiagram-v2
    [*] --> Active
    Active --> Idle: no animation (multi-surface)
    Idle --> Active: message / timer / pointer
    Active --> GameMode: fullscreen app detected
    GameMode --> Active: fullscreen leaves
    note right of Idle
        main loop blocks in GetMessageW
    end note
    note right of GameMode
        dock/bar/widgets hidden, genie/AI/snow/widgets paused,
        frame loop asleep, mouse hook removed
    end note
```

- **Idle**: each surface reports `awake`; when none are animated the loop blocks (idle CPU ≈ 0.03 %).
- **Game mode** (`update_fullscreen`): hides dock/menu bar/widgets, `Genie::pause`, `ai_usage::set_paused`, `snow::pause`, `widgets::pause`, and `taskbar::keep_hidden` on exit. Re-evaluated on every refresh.

## 9.7 Scalability limits of the background model

- Threads are **permanent or one-shot**, not pooled; the process intentionally runs ~28–30 threads (README). Each added feature tends to add a thread or a timer.
- **No work-stealing executor**; CPU-heavy CPU-path genie uses `std::thread::scope` with up to `min(cores, 16)` raster threads per frame.
- **One menu bar** on the primary monitor; secondary monitors only get docks. This is a product constraint, not a scaling one.
