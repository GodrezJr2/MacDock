# 5. Core Business Flows

This section traces the important end-to-end workflows. Each flow names the real functions and the thread it runs on. For the startup sequence see [04 §4.2](./04-solution-structure.md#42-entry-points-and-startup-flow).

---

## 5.1 The dock refresh cycle (the "heartbeat")

The dock is not a continuously rendering window; it **renders only when its inputs change**. The heartbeat is a 700 ms timer plus a per-frame input fingerprint.

```mermaid
sequenceDiagram
    participant Timer as TIMER_REFRESH (700ms)
    participant Dock as Dock::handle(Refresh)
    participant TB as taskbar
    participant Shell as Shell::app_windows
    participant Badge as badges
    participant Frame as Dock::frame
    participant Render as Dock::render
    Timer->>Dock: DockEv::Refresh
    Dock->>TB: keep_hidden()
    Dock->>Dock: update dark-mode flag / ensure_no_activate
    Dock->>Shell: enumerate app windows (with identity cache)
    Dock->>Badge: update_badges() (title (N) + toasts)
    Dock->>Dock: refresh() rebuild Item list (pinned + running + recents + stacks)
    Dock->>Frame: frame(dt) (magnification, bounces, auto-hide, snow)
    Frame->>Render: only if frame_key changed
    Render->>Render: glass (backdrop strips + lens) + icons + dots + badges
```

Key details:
- **Identity matching** (`dock.rs`): a window maps to a pinned item by `match_score` — profile-specific AUMID (4) > window AUMID (3) > process AUMID (2) > exe (1). `best_pinned_match` refuses ambiguous ties; `launcher_of` follows Squirrel-style launchers (`Update.exe`).
- **`frame_key`** (`dock.rs:1986`) is a `Vec<u64>` of every visual input (geometry, presence/scale, dot, bounce phase, badge text pointer, label, snow gen, backdrop gen). Identical key → no repaint. If only the backdrop generation differs, `only_backdrop` re-blits the cached icon layer instead of rebuilding it.
- **Magnification** uses a raised-cosine falloff on the *resting* layout (so magnified widths do not feed back): `target = 1 + (mag-1)·(cos(π·d/r)+1)/2`, smoothed with `cfg.ease(dt, 17, speed)`.
- **Re-render triggers besides the timer**: pointer movement, backdrop frame (`WM_BACKDROP`), wallpaper changes (`WM_SETTINGCHANGE`), display changes, toast polling, snow timer.

See [11 — Performance](./11-performance.md) for why this design keeps idle CPU ≈ 0.

---

## 5.2 Liquid Glass: live window capture

The dock plate shows the *real* windows behind it, bent like a lens. Pipeline:

```mermaid
sequenceDiagram
    participant Dock as UI thread
    participant Worker as glass-capture thread
    participant Closer as capture-close thread
    participant WGC as Windows.Graphics.Capture
    Note over Worker: CoInitialize MTA + own D3D11 device
    Dock->>Worker: Job::Update(region) on plate move/change
    Worker->>WGC: enum windows under region, CreateForWindow per window
    WGC-->>Worker: FrameArrived (thread-pool) → copy to texture
    Worker->>Worker: crop sub-rect, staging Map(READ) → Arc<Pixmap> strip
    Worker->>Dock: PostMessage(WM_BACKDROP, 2) "strips ready"
    Dock->>Worker: next tick try_lock(out) → take strips (never blocks)
    Dock->>Dock: comp = wallpaper strip; overlay strips; soften; liquid_glass()
    Worker->>Closer: Drop(Cap) → RemoveFrameArrived + session.Close + pool.Close
```

- **Scope**: only windows intersecting the plate, not our PID/desktop/taskbar, not cloaked, not fully transparent, max 8, stopping once an opaque non-layered window covers the region (`windows_under`).
- **Feed-forward freedom**: capturing a window never contains the dock itself, so there is no infinite feedback loop.
- **Failure handling** (`backdrop.rs`):
  - job stuck > 3 s → `hang::report_threads`, replace worker, drop strips → **wallpaper-only glass**;
  - `send` fails → replace worker and retry;
  - 3 restarts → live glass off for the run;
  - every `Close()` runs on the dedicated `capture-close` thread (a hung `Close()` cannot freeze the worker);
  - Windows 10 (no borderless capture) → live glass disabled to avoid the yellow capture border.
- **Fallback**: if capture is off or fails, `Dock::render` paints the cached wallpaper `frost`/`glass` instead. `LiveGlass:false` (`DockLiquidGlass` alias) forces wallpaper-only.

The lens itself is `gfx::liquid_glass` — a signed-distance-field rounded rect that shifts texture sampling inward near the rim (`pull = band·0.9·e²`) and adds a specular rim highlight weighted to the top edge. The dock caches the result keyed by geometry + window origin + backdrop generation.

---

## 5.3 Genie minimize / restore

```mermaid
sequenceDiagram
    participant Hook as mouse-hook thread
    participant UI as UI thread (Genie)
    participant Ev as WinEvent (MINIMIZESTART)
    participant GPU as D3D genie
    Note over UI: snapshots kept (periodic + on foreground + offline PNGs)
    Hook->>UI: WM_HOOK_DOWN → maybe_arm (pre-render p=0 into hidden overlay)
    Hook->>Hook: on button-up (still holding capture) ShowWindowAsync(overlay)
    Hook->>UI: WM_HOOK_UP
    Ev-->>UI: EVENT_SYSTEM_MINIMIZESTART → on_minimize_start → play()
    UI->>GPU: frame 1-2 draw at p=0
    UI->>UI: frame 3 → Then::Minimize (real ShowWindow under overlay)
    UI->>GPU: per-frame mesh (vblank-timed) until t>=1
    UI->>UI: hide_overlay + release GPU buffers
    Note over UI: Restore = play backwards, wait <=0.6s for windows, dissolve
```

- **Snapshots**: `grab` (screen StretchBlt + HALFTONE) or `grab_window` (`PrintWindow PW_RENDERFULLCONTENT`), full-res up to 2560 px, capped by byte budgets (`MAX_SNAPS 8`, `MAX_MINIMIZED 6`), persisted as PNG under `%LOCALAPPDATA%\MacDock\snaps` so pre-restart minimized windows still animate.
- **Timing**: animation time comes from DWM's vblank clock (`next_vblank` = `DwmGetCompositionTimingInfo.qpcVBlank + k·qpcRefreshPeriod`), so no frame lands early/late; duration from `Config::genie_secs`.
- **Multi-window**: minimizing/restoring all of an app's windows cascades each with a staggered delay (`STAGGER 0.05`); stacking order is tracked in `stack` so the real windows match the animation.
- **Fallback**: `genie_gpu` is tried once; on failure it logs and uses the CPU mesh rasterizer (`genie::raster`), which draws only the front window of a set.
- **System animation**: `MinAnimate` is turned off while MacDock runs and restored on quit/`--restore`.

---

## 5.4 Alt+Tab switcher and Windows-key hook

```mermaid
sequenceDiagram
    participant KB as WH_KEYBOARD_LL (hook thread)
    participant SW as switcher thread
    participant Pacer as pacer thread
    participant Icons as icon-loader thread
    KB->>KB: Alt down + Tab down → swallow, ACTIVE=true, post WM_SW_TAB
    SW->>SW: collect apps (virtual desktop + monitor filter), start SHOW_DELAY(90ms)
    SW->>Icons: request icons (tile::make) + glass capture (glass thread)
    SW->>Pacer: ANIMATING=true
    Pacer->>SW: WM_SW_FRAME per DwmFlush
    KB->>SW: Tab/Shift+Tab/arrows → WM_SW_MOVE
    KB->>SW: Alt up → WM_SW_COMMIT (post, pass key)
    SW->>SW: activate selected app (restore_all for minimized sets)
    Note over KB: TIMER_POLL 50ms commits if Alt released and hook missed it
```

- **Two threads for safety**: the hook thread does only `PostMessageW` (must answer within Windows' hook timeout); the switcher thread does all work; a pacer thread drives frames; icon and glass loading are further offloaded. A quick tap commits without showing the panel.
- **Key swallowing** is bounded: Alt+Tab keys are swallowed only with Alt down and no Win; Esc/arrows/Q/H only while `ACTIVE`; `TIMER_POLL` protects against a missed Alt release.
- **Windows key** (`winkey.rs`): a separate hook thread implements a *state machine* over Win press/release; a **lone tap** injects an unassigned VK `0xE8` (so Start stays shut) and posts `WM_HOTKEY` → Spotlight. It never swallows anything, so a timeout degrades to "no Spotlight", never a stuck key.

---

## 5.5 Spotlight

```mermaid
sequenceDiagram
    participant Trigger as Alt+Space / magnifier
    participant Fly as Flyout(Spotlight)
    participant L as launchpad CATALOG
    participant R as recent files worker
    Trigger->>Fly: open (centred, top)
    Fly->>L: read cached app list
    Fly->>R: load %APPDATA%\...\Recent (once)
    loop each keystroke
        Fly->>Fly: calc(query) + filter groups + page_rank + files
        Fly->>Fly: animate capsule height toward result count
    end
    Fly->>Fly: Enter → launch app / copy result / open page / open file / web
```

- **Ranking** (`launchpad::rank`): 0 prefix, 1 word-prefix, 2 initials prefix, 3 contains, 4 tight subsequence.
- **Grouping** (`spotlight::filter`): apps / settings pages / files, each with a guaranteed minimum number of rows (5/2/2) within an 8-row budget, sorted by best rank; the calculator row is first if present, the web-search row is always last.
- **Calculator** (`calc`): recursive-descent parser for `+ - * / x × ÷ ^ %` and parentheses; requires ≥1 operation and full consumption; Enter copies the formatted result.
- **Settings pages**: a static `PAGES` table with English/Indonesian/Chinese keywords matched as word prefixes.

---

## 5.6 Settings change propagation

```mermaid
sequenceDiagram
    participant S as Settings (fly_settings)
    participant Main as App::on_settings
    participant Cfg as Dock config (authoritative)
    participant Sub as Dock/Bar/Widgets/...
    S->>Main: Ev::Settings(Change::Set(Key, value, done?))
    Main->>Cfg: update_config(apply)
    alt
        Main->>Sub: live side effect (font, language, taskbar, genie, snow, win-key...)
    end
    Main->>Main: dock.settings_changed(old, done)
    Main->>Main: reconcile_displays() if SecondaryDocks changed
    Main->>Main: sync_config(source) → mirror to secondary docks
    Main->>Main: apply_genie_timing(); snow::set()
    Cfg->>Cfg: save() (atomic temp+rename; widget keys kept from disk)
    alt key needs restart
        S-->>User: show "Restart MacDock" banner
    end
```

- **Restart-only** keys (`fly_settings::needs_restart`): `MenuBar`, `DesktopWidgets`, `AppSwitcher`, `ClaudeUsageOAuth` — these are constructed once at startup, so the UI lights up "Restart MacDock".
- **All other keys** apply immediately.
- The settings window authors each change but the **dock's config is authoritative** and is the one saved.

---

## 5.7 Widget data & redraw

```mermaid
sequenceDiagram
    participant W as widgets window (UI)
    participant MW as widget-media thread
    participant WW as widget-weather thread
    participant FS as notes.txt/tasks.txt
    W->>W: TIMER_TICK every 5s
    W->>W: render() compares change key; early-out if unchanged
    W->>MW: media(want) once a Now-Playing tile exists
    MW-->>W: WM_WIDGET_DATA (generation bumped)
    W->>WW: weather(city) when stale (>30 min)
    WW-->>W: WM_WIDGET_DATA
    W->>FS: notes()/tasks() if mtime changed
    W->>W: draw changed tiles into cached glass
```

- **Layout**: `WidgetCfg` — ordered tiles (≤24), `Size` Small 1×1 / Wide 2×1 / Large 2×2, 1–4 columns, 5 glass styles, 4 corners + custom offset; first-fit shelf `pack()`.
- **Redraw key**: a single string of every displayed input; identical → no repaint.
- **Pause**: fullscreen a game → `widgets::pause(true)` kills the timer and pauses data workers.

---

## 5.8 Self-update

```mermaid
sequenceDiagram
    participant W as update worker
    participant Menu as Menu bar
    participant User
    W->>W: start() → wait 20s → check() every 6h
    W->>Menu: LATEST set
    Menu->>User: blue dot + "Update Available"
    User->>Menu: click → MessageBox Yes/No
    alt Yes
        Menu->>W: begin_install + install(version) on worker
        W->>W: download exe (≤64MiB) + .sha256
        W->>W: verify SHA-256, len ≥64KiB, "MZ" magic
        W->>W: write .update-new; rename exe→.update-old; rename new→exe
        W->>Menu: WM_UPDATE_DONE ok → BarAct::Restart
        Menu->>Menu: restart() spawns exe --restart; loop ends
        Note next start: update::cleanup() deletes .update-old
    else No
        Menu->>User: open release page
    end
```

Checksum-only verification (no Authenticode) is a documented residual risk — see [10 §10.7](./10-security.md#107-self-update).

---

## 5.9 Taskbar hide / restore and AppBar reservation

```mermaid
stateDiagram-v2
    [*] --> Visible
    Visible --> Hidden: taskbar::hide() (ABM_SETSTATE + ShowWindowAsync SW_HIDE, hook EVENT_OBJECT_SHOW)
    Hidden --> Hidden: keep_hidden() every 700ms / Explorer restart
    Hidden --> Visible: restore(false) on quit / panic / WM_ENDSESSION
    Hidden --> Visible: --restore (force) escape hatch
```

- **AppBars**: menu bar reserves the top strip, dock reserves the bottom strip (`SHAppBarMessage` via `taskbar::appbar_message`, which refuses unless the `Shell_TrayWnd` is Explorer's or MacDock's validated tray host). Maximized windows then stop at the strips.
- **Explorer restart**: `App` detects a new `explorer_pid` on refresh and calls `shell_restarted()` on bar + docks to re-register AppBars and re-hide the taskbar.
- **Show desktop (Win+D)**: `desktop_raised()` detects the desktop window lifted to the topmost band; `keep_over_desktop` re-raises the bar/docks above it so they do not vanish.

---

## 5.10 Tray-icon hosting

```mermaid
sequenceDiagram
    participant Fly as TrayFly
    participant Host as tray (Shell_TrayWnd)
    participant Apps as Every tray app
    Fly->>Host: opened → tray::start(hwnd)
    Host->>Host: create 0x0 topmost "Shell_TrayWnd" + 500ms re-raise timer
    Host->>Apps: broadcast TaskbarCreated (skip Lively)
    Apps-->>Host: WM_COPYDATA NIM_ADD/MODIFY/DELETE
    Host->>Fly: icons grid
    Fly->>Host: click → AllowSetForegroundWindow(pid) + send_mouse
    Fly->>Host: closing → tray::stop()
    Host->>Apps: broadcast TaskbarCreated (icons return to Explorer)
```

- Hosting is **scoped to the open flyout** because a foreign `Shell_TrayWnd` makes the Windows App SDK report the shell unsupported (WinUI apps crash at startup).
- Non-icon `WM_COPYDATA` (AppBar messages) is forwarded to Explorer with a 200 ms `SMTO_ABORTIFHUNG`.

---

## 5.11 Fullscreen detection (game mode)

`foreground_fullscreen_rect` (`main.rs:721`) decides whether the foreground window is a true fullscreen app (no caption, on a monitor, not an overlay tool, not the shell). When it is, `App::update_fullscreen` hides dock/menu bar/widgets, pauses genie, AI usage, snow and widgets, and the render loop sleeps — the documented behaviour is ~0.00 % CPU and small working set with a game in front. It is re-checked on every dock refresh (Explorer's `ABN_FULLSCREENAPP` is unreliable when its taskbar is hidden).

---

## 5.12 Drag-and-drop onto the dock

Covered end-to-end in [08 §8.9](./08-ui-and-windowing.md#89-drag-and-drop); summarized: OLE `IDropTarget` → `DockEv::DragFiles`/`DropFiles` → hit-test against published icon zones → `open_with` (desktop `ShellExecute` / packaged `ActivateForFile`) or `recycle` (`SHFileOperationW` with undo).
