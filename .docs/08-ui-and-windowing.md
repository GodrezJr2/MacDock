# 8. UI & Windowing (the "Frontend")

MacDock has no web or XAML frontend. Its "frontend" is a set of **layered Win32 windows**, each painted via `tiny-skia` into a top-down 32-bpp DIB and presented with `UpdateLayeredWindow` (premultiplied BGRA). This section documents navigation, windowing architecture, state management, panels, and interaction flows.

## 8.1 Windowing architecture

```mermaid
flowchart TB
    subgraph Layered["Layered windows (WS_EX_LAYERED)"]
        DockW["Dock (bottom, AppBar)"]
        BarW["Menu bar (top, AppBar)"]
        FlyW["Flyout / Settings (on demand)"]
        MenuW["MacDockMenu (modal popup)"]
        WidgetW["Widgets (bottom Z-order)"]
        GenieW["Genie overlay (topmost, click-through)"]
        FanW["Window fan (topmost)"]
        SnowW["Menu-bar snow (click-through)"]
        SwW["Switcher (topmost)"]
    end
    GPU["Genie GPU window (DirectComposition, no redirection bitmap)"]
    DockW -.genie overlay-.-> GenieW
```

Shared properties:
- `WS_EX_TOOLWINDOW` (no taskbar button), `WS_EX_TOPMOST`, `WS_EX_NOACTIVATE` for non-interactive overlays; `WS_POPUP`.
- A `Surface` (`gfx.rs`) wraps the memory DC + 32-bpp DIB; drawing is straight into it, then `present`/`present_part_alpha` pushes pixels and moves/resizes in one call.
- **No retained widget tree**: a surface is repainted from current state. Flyouts register hit rects as they draw (`Ui::hit`).
- **DPI**: `WM_DPICHANGED` triggers `DisplayChanged`; layout multiplies DIP constants by the monitor scale.

## 8.2 Navigation & the shell model

There is no page router. "Navigation" is opening one of several activatable surfaces:

```mermaid
stateDiagram-v2
    [*] --> Desktop
    Desktop --> Flyout: menu bar extra click
    Desktop --> Settings: logo menu / Settings item / macdock:settings
    Desktop --> Spotlight: Alt+Space / magnifier / Win tap (opt-in)
    Desktop --> Apps: Apps icon / Launchpad item / menu
    Desktop --> Switcher: Alt+Tab
    Desktop --> DockMenu: right-click icon
    Desktop --> WidgetsMenu: right-click widget
    Flyout --> Flyout: switching extras (closes previous)
    Flyout --> Desktop: Esc / click outside
    Settings --> Desktop: red light / Esc
    Spotlight --> App: Enter on result
    Switcher --> App: Alt release
```

Rules:
- Only **one flyout** at a time (`App::toggle_flyout` closes the previous); Settings and Edit Widgets share the `win` slot and are mutually exclusive.
- Clicking a menu-bar extra while it is open closes it; clicking a different one switches.
- Popups (`menu::track`) are modal with a nested message loop and capture the mouse; a click elsewhere dismisses.

## 8.3 State management

State is **imperative and per-surface**, not centralized in a store:

| State | Owner | Shared via |
| --- | --- | --- |
| Settings | `Config` in `Dock.cfg` (authoritative) | `App::on_settings`, `Config::save`/`save_key`, mirrored to secondary docks |
| Running apps/windows | `Dock` items (`Item.wins`) | `shell::app_windows` each refresh |
| App catalog | `launchpad::CATALOG` (static `Mutex`) | read by Apps + Spotlight |
| Widget layout | `widget_cfg::WidgetCfg` | `config.json["Widgets"]` |
| Widget data | `widget_data` statics + generations | `WM_WIDGET_DATA` + generation counters |
| AI usage | `ai_usage::SUMMARY` + generation | `summary()`, `generation()` |
| Genie snapshots | `Genie.snaps` + PNGs | internal |
| Media/power/wireless | module statics | pulled by flyouts/widgets |

Cross-thread sharing uses `Mutex<Option<T>>` result slots with generation counters, or `AtomicU64` generations, never shared mutable UI state. The UI reads snapshots; workers never touch UI objects.

## 8.4 The dock

**Structure**: an ordered `Vec<Item>` (`dock.rs`) with separators (`seps`), where an `Item` is pinned / running / Trash / Downloads stack / Batteries / Apps. Each `Item` carries animation state (`scale`, `presence`, `leaving`, `x`, `size`, `bounce_t`, attention), a `dot` (running indicator) with a sampled dark/light colour, `badge` text, and an `icon: Rc<Pixmap>`.

**Layout & magnification**: rest layout from icon size + padding; per-frame scale targets using a raised-cosine falloff within radius `r = 2.9·iconSize`; smoothed with `approach`. Wide items (batteries) never magnify. The layout is recomputed after settling so the plate width follows.

**Rendering** (`Dock::render`):
1. plate rect in DIPs → screen region;
2. wallpaper strip (`glass` scaled) as base;
3. live backdrop strips overlaid (`backdrop.draw`) + `soften`;
4. `gfx::liquid_glass` lens with specular rim, cached by key;
5. tint (`white_wash`/tint) from `DockTint`;
6. icon layer (`over`) with tiles (`tile::make`), dots, badges, divider, stack fan-out, snow;
7. presented via `Surface`.

**Interaction** (all converted to `DockEv`):
- Move → `Wake` (hover + magnify + label).
- Down/Up → click: activate/launch, minimize/restore all of the app's windows (via `Act`), or open stack/trash/batteries menus.
- RightUp → context menu (`menu::popup`): windows list, Keep in Dock, Show in Explorer, Change Icon, Quit, etc.
- Drag: reorder within the dock, drag out to remove; files dropped onto an icon open with it, onto Trash recycle.
- Auto-hide: eased slide; a 60 ms `TIMER_EDGE` wake when the pointer touches the bottom edge.

**Sleeping**: when settled and hidden the dock sets `awake=false`; the main loop blocks in `GetMessageW`.

## 8.5 The menu bar

`menubar.rs` — one layered window across the top of the primary monitor, reserved as a top AppBar. Layout (left→right): Logo, active-app name, File/Edit/View/Window/Help, then right-side extras in reverse from the edge: tray chevron, AI ring, battery, network, Apps, Search, Control Center, clock.

- **Active app name** comes from `EVENT_SYSTEM_FOREGROUND` (`on_foreground`), resolved per pid and cached (except `ApplicationFrameHost.exe` which hosts many UWP apps).
- **Generic menus** send real shortcuts: `Do::Keys` activates the remembered target window, sleeps ~90 ms, then `keybd_event`s the VKs (release reversed); `Do::KeysNow` sends without switching.
- **System menu**: Automatically Hide Dock, Check for Updates / Update Available, Open at Login, Sleep/Restart/Shut Down/Lock, Quit/Restart.
- **Text colour** follows wallpaper luminance (`load_frost` samples the strip; mean > 0.62 → dark text; near-neutral pixels recoloured).
- **Tick** (1 s) refreshes clock, battery, network, update dot, AI ring; `net-watch` reads connectivity every 5 s off-thread.
- **AppBar**: reserving the top strip makes maximized windows stop below it; `shell_restarted()` re-registers after Explorer restarts.

## 8.6 Flyouts, Settings and the `Content` trait

`flyout.rs` is the framework for every panel. A `Content` implementation:

```rust
trait Content {
    fn width(&self) -> f32;
    fn draw(&mut self, ui: &mut Ui) -> f32;
    // optional: click, click_at, right_click, press/drag/release (sliders),
    // hover, wheel, char/key, period_ms/tick, data, placed/opened/closing,
    // drag_area, stage, animating, motion, glass, escape...
}
```

- **Immediate mode**: `draw` paints into a DIP-scaled `Pixmap` and calls `Ui::hit(...)` for every interactive rect. `Flyout::spot_at` scans spots in reverse (last drawn wins). Mouse coords convert with the current scale/origin.
- **Open animation**: panels fade + grow from 96 % about the anchor (170 ms); glass windows spring in (420 ms); full-screen stage zooms from 108 % (240 ms). Reduce-motion snaps.
- **Focus**: popups take focus so text fields (Wi-Fi password, Settings dropdowns) receive `WM_CHAR`; `WM_ACTIVATE` inactive closes the flyout unless `stay_open` (window panels).
- **Glass**: screen capture + `blur(22·scale)` + `liquid_glass` lens + `shade_wash` + hairline rim. Spotlight re-cuts the lens as it grows.
- **Scrolling**: panel height is capped by the work area and 1000 DIP (`overflow`/`scroll`).

### Settings window (`fly_settings.rs`)
- A sidebar app with six pages (Dock, Appearance, Menu Bar, Desktop, Animation, General) — like macOS System Settings.
- 36 `Key` variants, each mapped to a `Config` field; `apply` clamps/rounds and reports change.
- Rows that do nothing in the current setup are hidden (tint rows when tint off, menu-bar options when bar off, etc.).
- The title row drags the window; traffic lights close/minimize; "Restart MacDock" banner for `needs_restart` keys.
- Colour picker uses the native `ChooseColorW`.

### Specific extras
| Extra | Behaviour pointers |
| --- | --- |
| Wi-Fi | scan/join; every WinRT call on an MTA worker; password only shown after a credentials failure; rescan every 15 s while open |
| Control Center | Wi-Fi/BT/dark/power/brightness/volume + now playing; slow reads cached, sliders coalesced (`push_job`) |
| Battery | charge/time/wear/cycles + measured/estimated power breakdown |
| AI | 5/30 min rates, 24 h chart, limits with pace projection, sessions |
| Calendar | 6×7 month grid, wheel/arrows, Christmas countdown |
| Tray | hosts notification icons while open (see §8.10) |

## 8.7 Desktop widgets

`widgets.rs` — one layered window kept at the bottom of the Z-order (on the wallpaper, under every app; raised above it only for Show Desktop). Tiles are glass drawn from the wallpaper, in five styles (frosted/clear/dark/tinted/vivid), with 12 kinds.

- **Layout** (`widget_cfg`): first-fit shelf packing into 1–4 columns; tiles Small/Wide/Large; corner or custom offset (clamped on-screen after display changes).
- **Rendering**: glass built once per wallpaper/display/layout change; only changed tile contents redraw (5 s tick + worker notify). Vivid style colours each card by its accent, with luminance-aware shading for readable text.
- **Interaction**: click opens the relevant app/settings; tasks toggle and media buttons act; drag moves with 4 px slop and 80 DIP corner snapping; right-click menu changes size/order/remove/snap/reset.
- **Workers** (`widget_data`): media, weather, notes, tasks; only for kinds on the desktop; paused on fullscreen.

## 8.8 Alt+Tab switcher

`switcher.rs` — a dark frosted panel with one large icon per app, most-recent-first, name under the selection. Opens on the monitor under the pointer (or the foreground app's monitor), lists only the current virtual desktop, optionally only that monitor (`SwitcherThisScreen`). Hover selects, click switches; Q quits, H minimizes; Esc cancels; a quick tap flips to the previous app. Runs on its own threads (see [09](./09-background-services.md)).

## 8.9 Drag and drop

- `dropfiles::Target` implements OLE `IDropTarget` on the dock window (STA, UI thread).
- `DragEnter/Over/Leave` push `DockEv::DragFiles` and report the effect from published **zones** (screen-px rects per icon, `Open`→COPY, `Trash`→MOVE, gaps→NONE).
- `Drop` reads `CF_HDROP` paths and pushes `DockEv::DropFiles`; `Dock::drop_files` dispatches:
  - Trash → `SHFileOperationW(FO_DELETE|FOF_ALLOWUNDO)` (recycle, undoable);
  - App → `open_with` (packaged via `ActivateForFile`, desktop via `ShellExecuteW` with quoted args; no target → per-file default open).

## 8.10 Tray hosting (the one deliberate shell impersonation)

When the `^` flyout opens, `tray.rs` creates a 0×0 topmost window of class **`Shell_TrayWnd`** and broadcasts `TaskbarCreated`; tray apps re-register their icons to MacDock via `WM_COPYDATA`, which the flyout draws as a grid. It stops (and re-broadcasts) when the flyout closes. A foreign `Shell_TrayWnd` makes the Windows App SDK think the shell is unsupported and can crash WinUI apps at startup, so this is strictly scoped. Lively Wallpaper is excluded from the broadcast because it treats `TaskbarCreated` as "Explorer restarted".

## 8.11 Spotlight, Apps, Launchpad

- **Spotlight** (`spotlight.rs`): a glass capsule that grows with results — calculator, apps, Windows settings pages, recent files, web search.
- **Apps** (`apps.rs`): the macOS 26 replacement for Launchpad — a glass window with category chips, a recents row, and search.
- **Launchpad** (`launchpad.rs`): the classic full-screen paged grid (opt-in via `LaunchpadStyle: "classic"`).
- All three consume the shared `launchpad::CATALOG` (enumerated once on a worker, icons loaded and cached).

## 8.12 User interaction flows (representative)

**Launch an app from the dock**: hover → magnify + label; click → `Dock::click` finds the item; if running → `Act::Restore`/activate (genie restore of minimized windows); if not → `shell::launch` + launch bounce.

**Minimize**: click the dock icon of a running app → `Act::Minimize{fg,wins}` → genie animation + `ShowWindowAsync(SW_MINIMIZE)` for all its windows under the overlay.

**Switch apps**: Alt+Tab → see switcher → release Alt → activate selection (restore all minimized windows of that app if the dock minimized them).

**Quick setting**: menu bar Control Center → toggle dark mode / change brightness; applied immediately via `sysctl`.

**Find something**: Alt+Space → type → apps/pages/files/result; Enter acts.
