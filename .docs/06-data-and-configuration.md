# 6. Data & Configuration

## 6.1 There is no database

MacDock has **no RDBMS, no ORM, no schema migrations, no stored procedures, no views and no indexes**. It is a local desktop tool. Persistence is entirely **JSON text files** plus a handful of PNG snapshots, all under `%APPDATA%\MacDock` or `%LOCALAPPDATA%\MacDock`:

| Store | Path | Format | Written by | Read by |
| --- | --- | --- | --- | --- |
| Settings | `%APPDATA%\MacDock\config.json` | JSON object (PascalCase keys) | `config.rs` (`save`, `save_key`), Settings, widget editor | `config.rs` (`load`, `read_disk`) |
| Widget layout | inside `config.json` under `"Widgets"` (legacy: `WidgetItems`/`WidgetPosition`/`WidgetOffset`) | JSON | `widget_cfg.rs` | `widget_cfg.rs`, `fly_widgets.rs` |
| Seen badges | `%APPDATA%\MacDock\seen.json` | JSON | `badges.rs` (`Seen::save`) | `badges.rs` (`Seen::load`) |
| Widget notes | `%APPDATA%\MacDock\notes.txt` | plain text (user-editable) | `widget_data.rs` | `widget_data.rs` |
| Widget tasks | `%APPDATA%\MacDock\tasks.txt` | plain text, one task/line (user-editable) | `widget_data.rs` | `widget_data.rs` |
| App recents | `%APPDATA%\MacDock\apps_recent.txt` | plain text (≤14 lines) | `apps.rs` | `apps.rs` |
| Power rest | `%LOCALAPPDATA%\MacDock\power.json` | `{"RestW": <f64>}` | `power.rs` (`flush`) | `power.rs` (`new`) |
| Wireless last | `%LOCALAPPDATA%\MacDock\batteries.json` | `[{"Id","Name","Level"}]` | `wireless.rs` | `wireless.rs` |
| Genie snapshots | `%LOCALAPPDATA%\MacDock\snaps\<hwnd>_<pid>_x_y_w_h.png` | PNG | `genie.rs` (`persist`) | `genie.rs` (`load_persisted`) |
| Logs | `%APPDATA%\MacDock\{panic,hang,genie,fan}.log` | text | panic hook, `hang.rs`, `genie.rs`, `fan.rs` | humans / support |

All config writes go through `config::write_atomic` (temp file + rename) so a crash or power cut cannot leave a half-written file.

## 6.2 `config.json` schema

Defined by `Config` (`config.rs:6-87`) and mapped to PascalCase keys in `to_value`/`from_value`. Defaults from `Config::default`. Values are validated and **clamped** on load; unknown keys are preserved in `extra` and re-emitted on save (forward compatibility with newer builds).

### Booleans

| JSON key | Field | Default | Meaning |
| --- | --- | --- | --- |
| `HideTaskbar` | `hide_taskbar` | `true` | Hide the Windows taskbar while running. |
| `MenuBar` | `menu_bar` | `true` | Show the menu bar. *(restart)* |
| `Genie` | `genie` | `true` | Genie minimize/restore. |
| `IconTiles` | `icon_tiles` | `true` | macOS squircle tiles behind icons. |
| `AutoHide` | `auto_hide` | `false` | Slide the dock away until pointer hits bottom edge. |
| `Badges` | `badges` | `true` | Red unread badges. |
| `TrayIcons` | `tray_icons` | `true` | Host tray icons behind `^`. |
| `AiUsage` | `ai_usage` | `true` | AI usage item in the menu bar. |
| `ClaudeUsageOAuth` | `claude_usage_oauth` | `false` | Read real Claude limits from Anthropic. *(restart)* |
| `ShowRecents` | `show_recents` | `true` | Last 3 quit apps after a divider. |
| `UpdateCheck` | `update_check` | `true` | Check GitHub at start + every 6 h. |
| `WindowFan` | `window_fan` | `true` | Fan out window snapshots on hover. |
| `WinKeySpotlight` | `win_spotlight` | `false` | Lone Win tap opens Spotlight. |
| `Snow` | `snow` | `true` | Snow in the menu bar (Christmas theme). |
| `DownloadsStack` | `downloads_stack` | `true` | Downloads item before Trash. |
| `DockBatteries` | `dock_batteries` | `true` | Batteries tile before Downloads. |
| `BatteryPercent` | `battery_percent` | `false` | Show battery % text. |
| `SecondaryDocks` | `secondary_docks` | `true` | Docks on secondary monitors. |
| `DesktopWidgets` | `desktop_widgets` | `true` | Desktop widgets. *(restart)* |
| `AppSwitcher` | `app_switcher` | `true` | macOS Alt+Tab. *(restart)* |
| `SwitcherThisScreen` | `switcher_this_screen` | `false` | Alt+Tab lists only current monitor's windows. |
| `ReduceMotion` | `reduce_motion` | `false` | Snap instead of animate. |
| `LiveGlass` / `DockLiquidGlass` | `live_glass` | `true` | Show windows through the dock glass (alias accepted). |
| `LaunchBounce` | `launch_bounce` | `true` | Bounce icon on launch. |

### Numbers (clamped)

| JSON key | Field | Default | Range |
| --- | --- | --- | --- |
| `IconSize` | `icon_size` | 52 | 16–128 |
| `Magnify` | `magnify` | 1.75 | 1.0–3.0 |
| `GenieDuration` | `genie_ms` | 560 | 150–1500 ms |
| `MagnifySpeed` | `magnify_speed` | 1.0 | 0.25–4.0 |
| `AutoHideDelay` | `hide_delay_ms` | 350 | 0–2000 ms |
| `AutoHideSpeed` | `hide_speed` | 1.0 | 0.25–4.0 |
| `DockTintStrength` | `dock_tint_strength` | 0.35 | 0–1 |

### Strings / enums / structures

| JSON key | Field | Default | Values |
| --- | --- | --- | --- |
| `Pinned` | `pinned` | 8 shell/AppsFolder items | `shell:AppsFolder\…`, `.lnk`, `.exe`, `macdock:apps` |
| `IconOverrides` | `icon_overrides` | `{}` | map item→image/exe |
| `Recent` | `recent` | `[]` | `{Key,Launch,Exe,Aumid,Name}` |
| `ClaudeLimit5h` | `claude_limit_5h` | `null` | u64 > 0 |
| `Seasonal` | `seasonal` | `"auto"` | `auto`\|`on`\|`off` |
| `DockTint` | `dock_tint` | `"none"` | `none`\|`auto`\|`dark`\|`light`\|`color` |
| `DockTintColor` | `dock_tint_color` | `"blue"` | named accent or `#RRGGBB` |
| `Language` | `language` | `"auto"` | `auto`\|`en`\|`id`\|`zh-CN` |
| `InterfaceFont` | `interface_font` | `"auto"` | font family or `auto` |
| `LaunchpadStyle` | `launchpad_style` | `"apps"` | `apps`\|`classic` |

### `Widgets` object (widget_cfg.rs)

```json
{
  "Widgets": {
    "Tiles": [ { "Kind": "clock", "Size": "s", "Accent": 0, "Text": "", "Date": "" }, ... ],
    "Columns": 2,
    "Scale": 1.0,
    "Glass": "frosted",
    "Position": "top-right",
    "Offset": { "x": 0, "y": 0 }
  }
}
```

- Kinds: `clock, digital_clock, date, month, battery, system, countdown, now_playing, ai_usage, notes, tasks, weather`.
- Sizes: `s` (1×1), `w` (2×1), `l` (2×2). Glass: `frosted|clear|dark|tinted|vivid`. Position: 4 corners or `custom`.
- Sanitised on load: kind whitelist, ≤24 tiles, text ≤60 chars, date ≤10, columns 1–4, scale clamp (0.7–1.4), accent clamp, `custom` without offset → `top-right`.

### ER-style diagram (logical entities)

```mermaid
erDiagram
    CONFIG ||--o{ PINNED_ITEM : has
    CONFIG ||--o{ ICON_OVERRIDE : has
    CONFIG ||--o{ RECENT_APP : has
    CONFIG ||--|| WIDGETS : contains
    WIDGETS ||--o{ WIDGET_TILE : packs
    WIDGET_TILE }o--|| KIND : is
    CONFIG ||--o{ SEEN_BADGE : "written to seen.json"
    CONFIG ||--o{ POWER_REST : "written to power.json"
    CONFIG ||--o{ WIRELESS_LAST : "batteries.json"
    CONFIG ||--o{ GENIE_SNAPSHOT : "snaps/*.png"
    CONFIG ||--o{ LOG : "*.log"

    CONFIG { string file "config.json" }
    PINNED_ITEM { string spec }
    ICON_OVERRIDE { string key string image }
    RECENT_APP { string key string exe string aumid string name }
    WIDGETS { int columns float scale string glass string position }
    WIDGET_TILE { string kind string size int accent string text string date }
    KIND { string id string default_size }
    SEEN_BADGE { string aumid int64 last_seen }
    POWER_REST { float rest_w }
    WIRELESS_LAST { string id string name int level }
    GENIE_SNAPSHOT { string file int hwnd int pid rect rect }
    LOG { string file text body }
```

## 6.3 Concurrency & consistency of the config file

- **Atomic writes**: `write_atomic` writes `config.json.tmp` then renames; on rename failure it falls back to a direct write.
- **Read-modify-write without locks**: `Config::save` and `save_key` read the disk, merge their keys, and write. `Config::save` explicitly keeps the on-disk `Widgets/WidgetItems/WidgetPosition/WidgetOffset` (the widget window owns those). The widget editor uses a `SAVES` counter to merge concurrent edits from the desktop right-click menu.
- **No file lock**: an external editor (or two MacDock paths) writing `config.json` concurrently can race and lose a write. See [15 §15.6](./15-code-health-analysis.md#156-race-conditions).
- **No version field**: forward compatibility is achieved by preserving unknown keys rather than a schema version.

## 6.4 Data lifecycle

```mermaid
flowchart LR
    FirstRun["First run: no config.json → defaults + AppsInDock migration, saved"] --> Load["Load: parse, clamp, preserve unknown keys"]
    Load --> Use["Applied live; some keys need restart"]
    Use --> Save["Save: atomic temp+rename; keep widget keys from disk"]
    Save --> Load
    subgraph Ephemeral["In-memory only"]
        Windows["window/app cache (Shell.procs/idents)"]
        Caps["capture textures / strips"]
        SnapMem["genie snapshots (RAM, bounded)"]
    end
    SnapMem -.evicted.-> DiskSnap["snaps/*.png"]
```

- **Retention**: `hang.log` keeps the last 60 000 chars; `genie.log` ~100 KB; `fan.log` ≤256 KB; AI-usage events older than 7 days are forgotten (`KEEP_SECS`); genie snapshots for dead/non-iconic windows are cleaned at startup (`clean_persisted`).
- **No secrets at rest**: the Claude OAuth token is read on demand from `~/.claude/.credentials.json` and never copied into MacDock files.

## 6.5 Identifying "schema drift" risks

- Adding a key is safe (unknown keys preserved). **Removing/renaming** a key is handled with aliases and migrations (e.g. `DockLiquidGlass`→`LiveGlass`, `WidgetItems`→`Widgets`, `AppsInDock` insertion), but the pattern is ad hoc — there is no migration framework. See [14 — Technical Debt](./14-technical-debt.md).
