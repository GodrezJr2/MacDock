# 11. Performance Analysis

MacDock's performance is a core product goal: the README publishes a C#→Rust comparison where memory fell from 320–379 MB to ~117 MB and idle CPU from up to 19 % of a core to ~0.03 %. This section explains *how* that is achieved, where the remaining costs are, and where bottlenecks/risks lie.

## 11.1 Design-level performance guarantees

| Technique | Where | Effect |
| --- | --- | --- |
| **Sleep when idle** | `main.rs` loop blocks in `GetMessageW` when `!awake` | ≈0 % idle CPU |
| **Render only on change** | `Dock::frame_key`, widget `change key` | No repaint when nothing moved |
| **Backdrop fast path** | `only_backdrop` re-blits cached icon layer | Avoids rebuilding icons/glass when only the captured window changed |
| **Cached glass** | `Dock.glass_layer` keyed by geometry + origin + backdrop_gen | Lens recomputed only on real change |
| **GPU genie** | `genie_gpu` | Frame cost independent of window size |
| **Dedicated capture threads** | `backdrop.rs` | UI never waits on capture |
| **Generation counters** | media/weather/AI/backdrop/widget saves | Consumers wake only on real change |
| **Bounded caches** | icon `DONE` (400), text (3000/400), switcher (48), fan, dials (3) | RAM capped |
| **Throttles** | backdrop ≤30 fps; snow 15 fps; network 5 s | Caps worst-case CPU |
| **Pause on fullscreen** | `update_fullscreen` | Game mode ≈0 % CPU |
| **Lazy data** | widgets read only kinds on screen; AI tails only recent files | Avoids needless I/O |

## 11.2 Measured costs (from the project's own logs/README)

| Scenario | Figure | Source |
| --- | --- | --- |
| Idle on desktop | 0.03–0.04 % CPU, ~117 MB private | README Performance |
| While magnifying | ~1.4–1.5 % CPU (45–49 % of one core) | README |
| Fullscreen game in front | ~0.00 % CPU, ~17 MB working set | README / CHANGELOG |
| Blur of a wide Alt+Tab panel | 32 ms → 9 ms (0.7.0) | CHANGELOG |
| Genie frame spacing on 144 Hz | 7.0–7.9 ms avg; ~0.1 ms CPU to present | README / genie.log |
| Wallpaper render | ~40 ms (cached / avoided via signature) | gfx.rs comment |
| Snapshot capture (StretchBlt) | ~12–22 ms (PrintWindow per window) | README / genie.rs |
| SystemParametersInfo broadcast | synchronous | genie.rs |

## 11.3 Expensive operations & where they run

| Operation | Cost | Thread | Notes / risk |
| --- | --- | --- | --- |
| Desktop/wallpaper render | ~40 ms | UI (guarded) | Only on fingerprint change or every 12th 5 s tick; cached 2 s and shared. |
| Wallpaper signature | <1 ms | UI | Hash of SPI path + background colour + Transcoded* file metadata. |
| Icon extraction (`Shell::icon`) | 1–20 ms | UI or launchpad worker | `app_icon` cache; a hang here once froze the dock. |
| Live glass readback | per window per update | capture worker | `Map` + row copy; `data()==data()` compare is O(pixels) (see risks). |
| Liquid Glass lens | per geometry/backdrop change | UI | Per-pixel SDF loop; cached. |
| Blur (3 box passes) | 9 ms for a wide panel | UI/switcher | Vectorized row-walking implementation. |
| Genie CPU raster | per frame, full-screen | UI + scoped threads | Only as fallback; front window only. |
| Genie GPU draw | ~0.1 ms CPU | UI | 98-vertex strip + MSAA resolve. |
| Text raster | GDI + tiny-skia | UI | Cached (measere + render). |
| Downloads folder listing | ≤1.5 s timeout | UI (blocking `recv_timeout`) | **Risk**: network drives/disconnected drives. |
| NVML init | ~0.6 s | flyout worker | Meter kept alive for the process. |
| Wi-Fi/Bluetooth WinRT | tens–hundreds ms | MTA workers | Never on UI (except some CC paths). |
| AI log tail | incremental; walk every 6 passes | `ai-usage` worker | Bounded by 7-day retention. |

## 11.4 Memory profile

Most private memory is the **one Direct3D device** shared by the glass lens and the GPU genie (the Intel iGPU driver alone reserves ~50 MB). Other contributors:
- Full-screen-resolution `Pixmap`s retained simultaneously in `Dock`: `frost`, `glass`, `wall_strip`, `behind`, `glass_layer`, `over`. Each is invalidated by geometry/DPI/wallpaper/backdrop changes.
- Bounded snapshot budget (`SNAP_BYTES_MINIMIZED 32 MB`, `SNAP_BYTES_ON_SCREEN 28 MB`, max 8/6).
- Icon caches (`Rc<Pixmap>` up to 256 px per entry; dock cache flushed at 400).
- Text caches per thread (measured 3000, rendered 400).
- Deliberate leak on capture restarts: an abandoned worker keeps its thread and D3D device (bounded by `MAX_RESTARTS = 3`).

## 11.5 Bottlenecks and optimization opportunities

1. **Downloads menu blocks the UI up to 1.5 s** (`Dock::downloads_menu` `rx.recv_timeout`). Recommendation: open the menu immediately with a spinner and fill asynchronously (the worker already exists).
2. **Genie snapshot from the dock runs partly on the UI thread** (`capture(sync=true)` + `grab_windows` up to 600 ms). Recommendation: snapshot on the calling thread only for the front window, show overlay immediately, fill others as captured.
3. **`Captures::update` compares full crops with `data()==data()`** every update — O(pixels) per window. Recommendation: compare a cheap hash/size counter or rely on the `fresh` flag.
4. **Wallpaper re-render on UI thread** (~40 ms). It is well-guarded, but moving it entirely to a worker with a "no change" token would remove the last multi-frame UI stall.
5. **Desktop-wide `Pixmap` clones** (e.g. `wall_strip.clone()` at screen resolution) cause allocation churn on resize/backdrop change. Recommendation: reuse buffers or reference-count.
6. **`SPI_SETANIMATION` broadcast is synchronous** at Genie start/stop. Recommendation: a background broadcast if Windows allows, or set the preference without `SPIF_SENDCHANGE` (already never written to the profile).
7. **Per-frame `Vec<u64>` allocation** in `frame_key`. Recommendation: reuse a scratch buffer (minor).
8. **`Shell.procs` clears wholesale at 400 entries** losing all cache. Recommendation: age-based eviction.
9. **Threads are one-per-feature** (~28–30). Not a cost per se, but consider consolidating idle sleep loops.
10. **Synchronous WMI/Bluetooth in some Control Center click paths** (power mode, bluetooth toggle) — route all through the existing worker pattern.

## 11.6 N+1 / repeated-work patterns

- **Window enumeration every 700 ms** (`Shell::app_windows`) — unavoidable for correctness, mitigated by the identity cache (re-ask every ~5 s, never for hung apps). This is the closest analogue to an "N+1": one window enumeration per refresh, not per item.
- **Icon re-lookup on display change** — fixed in 0.6.3 by reusing loaded icons (CHANGELOG).
- **AI usage folder walk every 6 passes**, with a "hot files" list between walks — deliberate anti-N+1.

## 11.7 Network inefficiencies

- The update check runs only every 6 h and after 20 s at start; latest-release is a single small GET.
- Weather is cached 30 min per city; media is local WinRT (no network).
- No polling of remote endpoints on the UI thread (the one exception is the manual "Check for Updates" menu action, which calls `update::check()` inline — see risks).

## 11.8 Synchronization bottlenecks

- `CAP_DEV` mutex is held while creating a D3D device on worker startup (serialises worker replacements only).
- `Shared.out` uses `try_lock` (non-blocking) — no UI stall.
- Launchpad `CATALOG` mutex is held while copying the list/icons on the UI thread — short but proportional to app count.
- `hang`'s `THREADS`/log mutexes are only touched on hang.

## 11.9 Recommended performance backlog (by impact)

| Priority | Item | Expected win |
| --- | --- | --- |
| High | Async Downloads menu | Removes a 1.5 s UI stall |
| High | Async genie snapshot | Removes up to ~600 ms UI stall on minimize-all |
| Medium | Crop-change detection via hash | Less worker CPU on video behind dock |
| Medium | Off-thread wallpaper render | Removes residual frame hitches |
| Medium | Reuse big buffers | Lower allocation churn / GC-free but allocator pressure |
| Low | Scratch buffer in frame_key | Minor |
| Low | Age-based icon caches | Memory stability |
