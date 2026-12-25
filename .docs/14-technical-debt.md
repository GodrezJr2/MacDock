# 14. Technical Debt & Recommendations

This section names the real architectural and code-level debt, explains *why* it exists, and prioritizes fixes by impact. It complements [15 — Code Health](./15-code-health-analysis.md), which lists dead code, dependencies and races concretely.

## 14.1 Architectural weaknesses

### 14.1.1 Monolithic single crate (~27 k lines across 44 flat modules)
Everything is in one crate and one flat `src/` directory; there is no internal crate boundary. `main.rs` declares 44 modules and coordinates them by hand.

- **Why:** single-binary simplicity, no cross-crate friction, fast iteration for a solo project.
- **Cost:** the compiler cannot enforce layer boundaries; `dock.rs` (2,616 lines) is a god-object; changes ripple widely.
- **Recommendation:** extract pure logic (`config`, `gfx` primitives, `i18n`, `widget_cfg`, `update::parse`, `badges::from_title`) into small internal crates or `mod` groups with explicit `pub` surfaces. Do not over-split — a *few* boundaries (core/render/integration/ui) would pay off.

### 14.1.2 `Dock` is ~80 fields (a god object)
`Dock` holds items, glass layers, backdrop, barriers, snow, fan wiring, timers, reserve state, caches, etc.

- **Cost:** hard to reason about, large `frame`/`render`/`handle`.
- **Recommendation:** split into `DockModel` (items/refresh), `DockRender` (glass/icon layers), `DockInput`, `DockAppBar`. Keep the public `Dock` as a thin façade.

### 14.1.3 Settings that need a restart
`MenuBar`, `DesktopWidgets`, `AppSwitcher`, `ClaudeUsageOAuth` are constructed once at startup (`main.rs`), so changing them requires restarting.

- **Why:** those subsystems are threads/windows created at process start.
- **Recommendation:** make them hot-swappable (start/stop the bar, widgets thread, switcher, AI worker on toggle) — the pattern already exists for `Genie` (created/stopped in `on_settings`).

### 14.1.4 Ad-hoc schema versioning
Config compatibility is handled by preserving unknown keys, aliases (`DockLiquidGlass`→`LiveGlass`) and one-off migrations (`WidgetItems`→`Widgets`, `AppsInDock`). There is no version field or migration registry.

- **Recommendation:** add a `"Version"` key and a small ordered migration list; document that unknown keys are preserved.

### 14.1.5 Blocking calls still on the UI thread
Notable leftovers: Downloads menu (up to 1.5 s), genie snapshot-from-dock (up to ~600 ms), some Control Center click paths (power mode/Bluetooth), on-demand `update::check()` from the menu, wallpaper render (~40 ms). These are bounded and partly mitigated, but they violate the otherwise-clean "offload anything that blocks" rule.

- **Recommendation:** route all through the existing worker + `WM_*` pattern (see [11 §11.5](./11-performance.md#115-bottlenecks-and-optimization-opportunities)).

### 14.1.6 Duplicated "glass/window" plumbing
`dock.rs`, `menubar.rs`, `flyout.rs`, `widgets.rs`, `switcher.rs`, `snow.rs`, `fan.rs` each create layered windows, manage timers, and present surfaces with slightly different code.

- **Recommendation:** a small `layered_window` helper (create/present/blend/track-leave) would remove repetition.

## 14.2 Code smells

| Smell | Location | Note |
| --- | --- | --- |
| Long functions | `Dock::frame`/`render`/`refresh`; `Spark` widgets `draw_all`; `switcher::render` | Hard to test in isolation. |
| Many numeric constants | nearly every module | Magic numbers for layout/timing; documented in comments but not centralised. |
| Thread-local globals | `snow.rs`, `fan.rs`, `switcher.rs`, `tray.rs`, `menu.rs`, `dock.rs` | Used for thread-affine state; safe but implicit. |
| Panic-on-poison avoided mostly, but `fan::open_for` uses `unwrap()` | `fan.rs` | A panicked holder would poison and panic the dock. |
| `unsafe impl Send` on COM/D3D wrappers | `gfx.rs`, `power.rs`, `backdrop.rs` | Necessary for thread transfer; correctness depends on documented free-threading. |
| Large enums with 30–80 variants | `fly_settings::Key`, `Extra`, `Cmd`, `BarAct` | Manageable but verbose match arms. |
| `expect`/`unwrap` in a few paths | e.g. `embed_manifest` (build), some tests | Build-time ok; runtime ones should be audited. |
| Config read-modify-write without locking | `config.rs` | Concurrent writers can lose data (see 15.6). |

## 14.3 Tight coupling

- `main.rs` knows the concrete types of nearly every subsystem (`Dock`, `MenuBar`, `Genie`, `Flyout`, `Settings`), so adding a surface means editing `main.rs`, `Extra`, `Cmd`/`BarAct`, and the flyout factory.
- `dock.rs` reaches directly into `backdrop`, `fan`, `snow`, `dock_snow`, `wireless`, `badges`, `taskbar`, `menu`, `tile`, `shell`, `gfx` — the highest fan-out in the codebase.
- `fly_cc`, `fly_battery`, `fly_wifi`, `widget_data` all couple to `sysctl`/`power`/WinRT; acceptable but means those modules cannot be tested without Windows.

## 14.4 Scalability limitations

- **Desktop shell, one user, one machine.** There is no scaling dimension in the cloud sense. The limits are:
  - one menu bar (primary monitor only); extra monitors get docks only;
  - ~28–30 threads and many full-screen `Pixmap`s (RAM ~117 MB baseline);
  - Windows-11-only;
  - single-maintainer bus factor.
- If product scope grew (e.g. more monitors in the menu bar, more widgets, plugin system), the current "one thread/timer per feature" and "god-object dock" patterns would strain.

## 14.5 Refactoring opportunities (prioritized)

| Priority | Opportunity | Impact | Risk |
| --- | --- | --- | --- |
| P0 | Offload blocking UI paths (Downloads, genie snapshot, WMI/Bluetooth, update check) | Removes visible freezes | Low |
| P0 | Add `cargo test` to CI (pure subset) | Catches regressions | Low |
| P1 | Introduce `layered_window` helper + extract `gfx` primitives into an internal module group | Reduces duplication, clarifies boundaries | Medium |
| P1 | Split `Dock` into model/render/input/appbar | Maintainability | Medium-High (large refactor) |
| P1 | Make restart-only settings hot-swappable | UX + fewer restarts | Medium |
| P2 | Config schema version + migration registry | Safe evolution | Low |
| P2 | Authenticode verification on update + zeroize secrets | Security | Low |
| P2 | Consolidate worker/sleep loops into a small scheduler abstraction | Fewer threads, clearer lifecycle | Medium |
| P3 | Centralise layout constants per surface | Consistency | Low |
| P3 | Fuzz/soak harness | Robustness | Low |

## 14.6 Migration risks

- **Rename/remove config keys** breaks users' saved configs unless aliases are added (the project has done this well for two keys, but ad hoc).
- **Windows version drift**: newer Windows builds may change shell internals (`Shell_TrayWnd`, WGC, AppBar behaviour); the `Shell_TrayWnd` host and taskbar hiding are the most fragile integrations. Keep feature detection and fallbacks.
- **GPU driver behaviour**: D3D device loss, WGC capture stalls, NVML quirks — already partially handled (device recreation, capture isolation); keep the restart/fallback paths.
- **Antivirus heuristics**: the version resource and signing reduce false positives; unsigned builds remain a risk.

## 14.7 Documentation & process debt

- No generated API docs; module headers are excellent and serve as the de-facto design docs (this documentation mirrors them).
- No issue/PR templates visible; bus factor of one; no reviewer besides the maintainer.
- README is unusually thorough (privacy, performance, known limits) — a strength to preserve.
