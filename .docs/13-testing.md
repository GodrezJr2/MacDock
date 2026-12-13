# 13. Testing Analysis

## 13.1 Inventory

- **107 `#[test]` functions** across the crate; **35 are `#[ignore]`** (manual, benchmark, or desktop/GPU-dependent).
- Tests are **inline `#[cfg(test)] mod tests`** in the same files (plus a few `#[cfg(test)] #[test]` free functions like `gfx::ico_…`).
- There is **no separate `tests/` integration crate**; `tests/fixtures/icon-sizes.ico` is used by a unit test.
- **CI does not run tests** — the release workflow only builds. Tests are a developer/desktop activity.

### Where tests live (by area)

| Module | Test focus |
| --- | --- |
| `config.rs` | tint parsing/defaults/round-trip, interface font, language round-trip, secondary docks default & legacy migration, LiveGlass alias |
| `gfx.rs` | ICO frame selection, blur equivalence (fast vs reference), solid background, wallpaper load, PNG round-trip, smooth-text measurement vs filtered glyphs |
| `dock.rs` | item identity/match_score, best pinned match ambiguity, Squirrel launcher ownership, snapshot of dock rendering |
| `dock_snow.rs` | plough/bank/spill/regrow invariants |
| `snow.rs` | layout/flake behaviour |
| `tile.rs` | squircle/tile generation, dominant colour |
| `badges.rs` | title `(N)` parsing, withdraw grace |
| `switcher.rs` | app listing/filter, label width, the `min > max` clamp crash regression |
| `genie.rs` | `bench` (ignored): raster timing, grab timing, vblank steps, GPU texture identity |
| `spotlight.rs` | calculator, ranking/filtering, page search |
| `apps.rs` | category, recents, filtering |
| `launchpad.rs` | rank, initials, subsequence, enumeration (`load_now`, ignored) |
| `widget_cfg.rs` | packing (iPadOS-like gap filling), migration |
| `widgets.rs` | snapshot aids |
| `power.rs` | battery/EMI parsing (some desktop-dependent) |
| `wireless.rs` | HID++/EWEADN parsing, withdraw behaviour |
| `ai_usage.rs` | log parsing, dedupe, blocks, limits |
| `claude_oauth.rs` | response parsing |
| `update.rs` | version compare, checksum |
| `i18n.rs` | language resolve, format |
| `display.rs` | secondary above/left with mixed DPI (ignored) |
| `main.rs` | secondary toggle preserves primary (ignored, needs extended display) |
| `winkey.rs` | lone-tap state machine |
| `tray.rs` | icon withdraw grace |
| `framework/flyout` | snapshot aids |

## 13.2 What is well covered

- **Pure logic**: config parsing/clamping/round-trip, ranking/search algorithms, calculator, packing, version comparison, SHA-256, log parsing/dedupe, tint/colour parsing, ICO decode.
- **Pixel/algorithm correctness**: blur fast-vs-reference equivalence, PNG round-trip, text measurement vs glyph filter, squircle tiles.
- **Regression guards** named after real bugs (e.g. switcher clamp crash; PNG striping; secondary dock toggle not quitting).
- **Benchmarks** (ignored) to protect the animation/capture hot paths.

## 13.3 Coverage gaps

| Area | Gap |
| --- | --- |
| **UI/windowing** | Layered-window rendering, hit-testing in flyouts, menu navigation, dock drag/reorder are largely untested (desktop-dependent). |
| **Win32 integration** | AppBar reservation, taskbar hide/restore, Explorer-restart handling, show-desktop, fullscreen detection only have ignored/manual tests. |
| **Capture pipeline** | Recovery from stuck workers, restart limits, wallpaper fallback — not unit-tested (hard to simulate WGC). |
| **Genie** | Only benches; no automated assertion of animation geometry or restore ordering. |
| **Network** | `update`, `claude_oauth`, weather fetch use real HTTP or none — no recorded-response tests or mocked transport. |
| **Multi-monitor / DPI** | Ignored tests require hardware; mixed-DPI edge cases risky. |
| **i18n completeness** | No test that every key exists in both `id()` and `zh()` (gaps exist, especially Indonesian). |
| **Config concurrency** | No test for concurrent `save`/`save_key` races or external edits. |
| **Security** | No fuzz tests for tray `WM_COPYDATA` or drop paths. |
| **Long-running/leak** | No soak test; deliberate capture-restart leaks untested for bounds. |

## 13.4 Test strategy recommendations

1. **Add a `cargo test` job to CI** (at least the non-ignored, non-desktop tests). Currently regressions in pure logic are only caught by the developer.
2. **Separate unit vs desktop tests** with features/tags so CI can run the pure subset reliably on `windows-latest`.
3. **Introduce a headless rendering harness** for `tiny-skia` surfaces (many drawing functions are pure given a pixmap) to snapshot-test dock/flyout/widget frames without a real desktop.
4. **Record/replay HTTP** for `update` and `claude_oauth` (inject a transport trait).
5. **Fuzz** the parsers (tray buffers, ICO/PNG decode, JSONL log lines, `WM_COPYDATA`) with `cargo-fuzz` or `arbitrary`.
6. **Soak/leak tests**: run capture restart cycles and assert device/thread counts stay bounded.
7. **Property tests** for `pack` (no overlap, in-bounds), `rank` (monotonicity), `calc` (parse/round-trip), `from_value`/`to_value` (idempotence for all keys).
8. **i18n completeness check** in a test: iterate `ALL` keys and assert presence in each language table (or document intentional fallbacks).

## 13.5 Testing the desktop behaviours manually

Because much of the product is OS-integrated, a manual matrix is recommended (and partly encoded in the ignored tests):

- Multi-monitor: docks on secondary, mixed DPI, `SecondaryDocks` toggle, `SwitcherThisScreen`.
- Taskbar lifecycle: hide → quit restore, kill → `--restore`, Explorer restart, show desktop (Win+D).
- Genie: minimize/restore single and multi-window, hung app, elevated window, pre-restart minimized window.
- Capture: video behind dock, live wallpaper/slideshow, disconnected/network Downloads folder, GPU reset.
- Update: success, broken download (checksum mismatch), read-only folder (rollback), signed vs unsigned.
- Settings: every key applies live or shows restart; Reset to Defaults; language switch; interface font.

## 13.6 Test quality observations

- Good use of **deterministic seeds** in fuzz-like tests (`blur`, snow RNG).
- Some tests are **environment-coupled** (COM init, wallpaper presence, `include_bytes!` ICO) — fine on Windows, would fail elsewhere; acceptable for this project.
- Several **`#[ignore]` benches double as smoke tests**; they require an interactive desktop.
