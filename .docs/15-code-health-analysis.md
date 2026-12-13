# 15. Code Health Analysis

Concrete findings for dead code, dependencies, coupling, complexity, races and hotspots.

## 15.1 Dead code

Rust warns on unused items in a binary crate, so truly dead code is limited. Observed candidates (verify with `cargo build` warnings):

- **Test/bench-only items** gated by `#[cfg(test)]` or `#[ignore]` (e.g. `genie::mod bench`, snapshot aids in `flyout.rs`, `launchpad::load_now`). Not dead, but shipped code paths never exercise them.
- **`Config::extra_str`** — used for unknown-key pass-through; keep.
- **`gfx::soften`** — used in the dock glass path.
- **Legacy config keys** (`WidgetItems`, `WidgetPosition`, `WidgetOffset`, `DockLiquidGlass`) — read for migration only; intentionally retained.
- **Possible unused helpers**: `gfx::draw_pixmap_aa` (used by fan), `genie_gpu::Gpu::draw` (test only), `power::Reading::draw_w` (used). No large dead modules found.
- **`#[allow(dead_code)]`**: `find src -name '*.rs'` shows a few suppression attributes for test/feature-gated helpers; none indicate abandoned subsystems.

> **Assumption**: because the project builds with warnings, running `cargo build --release 2>&1` and reviewing `dead_code` warnings would produce the authoritative list; the above reflects a source review.

## 15.2 Unused / heavy dependencies

- Direct dependencies are minimal and all used: `windows`, `windows-core`, `tiny-skia`, `serde_json`, `embed-manifest` (build).
- **`windows` features are very broad** (~70 feature flags enabled in `Cargo.toml`). Many are needed across WinRT/Win32/WGC/D3D, but some subsets (e.g. `Win32_Media_Audio` vs Core Audio usage, `Win32_System_Wmi`, several `Graphics_*`) could be audited to trim compile time and binary size. This is the main "dependency weight" lever, not unused crates.
- **No obviously unused crate**. `Cargo.lock` has 37 packages, mostly transitive Microsoft/Windows metadata and `tiny-skia`'s deps.
- **Runtime-loaded libraries** (not link-time deps): `nvml.dll`, `winsqlite3.dll`, `powrprof.dll`, `winhttp.dll` — loaded via FFI with graceful failure.

**Recommendation:** run `cargo +nightly udeps` (or `cargo machete`) to confirm; audit the `windows` feature list.

## 15.3 Circular dependencies

- **Compiler-level:** impossible between Rust modules in a single crate (the compiler rejects cycles). The module graph in [02 §2.5](./02-architecture.md#25-dependency-graph-internal-simplified) is acyclic in the *type* sense.
- **Runtime-level:** there is intentional bidirectional coupling **only through the global event queue** (`push(Ev)` ↔ `EVENTS` in `main.rs`), which is the designed decoupling mechanism, and through shared statics (e.g. `debug` generations). This is not a cycle in code ownership.
- **No cyclic crate dependencies** (single crate).

## 15.4 Large / complex modules (hotspots)

| Module | Lines | Metrics / concern |
| --- | --- | --- |
| `dock.rs` | 2,616 | God object (~80 fields), long `frame`/`render`/`refresh`; highest fan-out. **Highest-risk module.** |
| `widgets.rs` | 1,694 | 12 tile renderers + layout + input in one file; large `draw_all`. |
| `genie.rs` | 1,651 | Complex state machine (arming, animation, persistence, fallbacks). |
| `menubar.rs` | 1,430 | Layout, menus, extras, update flow, WinRT net. |
| `gfx.rs` | 1,271 | Many independent pixel routines; cohesive but broad. |
| `flyout.rs` | 1,257 | Framework + glass + animation; the panel contract. |
| `fly_settings.rs` | 954 | 36 keys + rendering + native pickers. |
| `wireless.rs` | 959 | Five protocol parsers + tile drawing. |
| `switcher.rs` | 904 | Multi-thread orchestration + rendering. |
| `i18n.rs` | 828 | Two large string tables (expected). |
| `main.rs` | 968 | Orchestration of all subsystems. |

These are the "high-complexity" files. `config.rs`, `shell.rs`, `gfx.rs` primitives are cohesive and testable.

## 15.5 High-risk modules (by blast radius)

1. **`dock.rs`** — a crash/freeze here kills the whole shell UI (taskbar already hidden); every OS interaction converges here.
2. **`backdrop.rs`** — documented history of hard freezes inside the capture API; isolation is critical.
3. **`genie.rs` / `genie_gpu.rs`** — GPU device lifetime, raw snapshot keys, hook arming.
4. **`taskbar.rs` / `tray.rs`** — impersonation and taskbar hide/restore; failing to restore leaves the user without a taskbar (mitigated by `--restore`, panic hook, `WM_ENDSESSION`).
5. **`shell.rs`** — cross-process calls (`ShowWindow`, `AttachThreadInput`, `SendMessageTimeout`) that can block on hung apps.
6. **`update.rs`** — replaces the running executable.
7. **`config.rs`** — corrupt config = lost settings; mitigated by atomic writes.

## 15.6 Race conditions

| Race | Module | Severity | Notes |
| --- | --- | --- | --- |
| Config read-modify-write without a file lock | `config.rs` (`save`, `save_key`) | Medium | Two writers (app + external editor, or two code paths) can lose a write; `Widgets` keys are explicitly merged but general keys are not. |
| Genie arm atomics (`OVERLAY`, `SHOW_ON_UP`, `ARMED_FOR`, `ARM_X/Y`) are `Relaxed` | `genie.rs` | Low-Medium | A very fast click can miss the pre-arm and rely on the `MINIMIZESTART` path; no memory-ordering edge between hook and UI. |
| `dropfiles::Target::has_files` is a `Cell<bool>` in COM callbacks | `dropfiles.rs` | Low | Safe while OLE calls stay on the STA thread (they do); marshalling elsewhere would be UB. |
| First `DragOver` may precede zone publication | `dropfiles.rs`/`dock.rs` | Low | A drag can report `DROPEFFECT_NONE` for the first frame over a valid icon. |
| `genie_gpu` texture cache keyed by `Arc::as_ptr` | `genie_gpu.rs` | Low-Medium | Address reuse could return a stale texture; capped at 8, no generation counter. |
| `fan::PENDING`/`KEY` mutex `unwrap()` | `fan.rs` | Low | Poison would panic the dock. |
| `switcher` `end()` `PeekMessage` best-effort vs hook posting | `switcher.rs` | Low | Guarded heuristically (`WM_SW_TAB` presence). |
| `backdrop` `Latest` mutex held by frame handler and worker | `backdrop.rs` | Low | `fresh` flag may be consumed a frame late; guarded by rect/crop checks. |
| Stuck capture worker replaced without stopping old | `backdrop.rs` | Accepted | Intentional leak, bounded by 3 restarts. |
| `Shell.procs` cleared wholesale at 400 | `shell.rs` | Low | Not a race but a cache cliff. |

None of these are known data-corruption bugs in normal single-user operation; they are robustness edges.

## 15.7 Security hotspots

- `tray.rs` `WM_COPYDATA` parser (untrusted input from any process while host lives).
- `dropfiles.rs` file paths from drag data → `ShellExecute`/`ActivateForFile`.
- `update.rs` downloaded binary swap.
- `claude_oauth.rs` bearer token in a WinHTTP header.
- `fly_wifi.rs` password handling.
- `genie.rs`/`gfx.rs` image decoding (WIC) of arbitrary PNG/ICO files.

See [10 — Security](./10-security.md).

## 15.8 Concurrency smells

- **`unsafe impl Send`** on `SendBitmap` (`gfx.rs`), `Sendable<Device>` (`backdrop.rs`), `Nvml`, `PowerMeter` (`power.rs`) — soundness relies on documented OS guarantees (WIC free-threading, D3D11 multithread protection, NVML thread-safety assumption).
- **Detached threads** not joined at shutdown (launchpad, tray, widget workers, capture workers on restart).
- **`TerminateProcess` at exit** deliberately avoids DLL-detach deadlock but means `Drop` impls do not run for the last objects (acceptable; cleanup already done explicitly).

## 15.9 Robustness positives

- Atomic config writes; panic hook restores taskbar.
- Hang watchdog with stack sampling (rare and valuable).
- Capture isolation + restart budget + wallpaper fallback.
- Genie GPU→CPU fallback.
- Bounded caches and generation counters.
- `--restore` escape hatch.

## 15.10 Suggested mechanical checks

- `cargo build --release` and triage `dead_code`/`unused` warnings.
- `cargo clippy -- -D warnings` (not currently in CI).
- `cargo udeps` / `cargo machete` for dependency audit.
- `cargo audit` for crate advisories (`windows`, `tiny-skia`, `serde_json`).
- Add `cargo test` (pure subset) and `cargo clippy` to CI.
- A simple `grep` for `unwrap()`/`expect()` in non-test code to audit panic paths.
