# 3. Technology Stack

MacDock deliberately keeps its dependency surface tiny. `Cargo.lock` lists **37 packages total** (including transitive build deps), and only **four runtime crates** plus one build crate are declared in `Cargo.toml`.

## 3.1 Direct dependencies

| Crate | Version | Where used | Why | Alternatives considered / possible |
| --- | --- | --- | --- | --- |
| `windows` | 0.58 | Everywhere (Win32, WinRT, COM, D3D11, DirectComposition, WGC, WMI, shell, accessibility) | Official Microsoft-generated Rust bindings; one crate with `features` gating, so no manual FFI for most APIs. | `windows-sys` (raw, no COM ergonomics); manual `#[link]` FFI (used selectively for winsqlite3, NVML). |
| `windows-core` | 0.58 | `windows` re-export companions (`PCWSTR`, `Interface`, `Result`) | Companion types for `windows`. | — |
| `tiny-skia` | 0.11 (features `std`, `simd`) | `gfx.rs` and all drawing (dock, bar, flyouts, widgets, switcher, snow) | Pure-Rust 2D rasterizer with SIMD; renders straight into the DIB with no copy; good AA/quality. | `skia-safe` (native Skia, larger binary, build complexity); Direct2D (GPU, but different architecture and less control over exact pixel ops); `raqote`. |
| `serde_json` | 1 | `config.rs`, `widget_cfg.rs`, log parsing helpers | Human-editable `config.json`, tolerant unknown-key preservation. | `toml`/`ron` (less familiar to users), `serde` + derive (heavier; the code hand-maps keys to keep C# compatibility). |
| `embed-manifest` (build) | 1.4 | `build.rs` | Embeds Windows application manifest (DPI v2, comctl32 v6). | Hand-written RC/`.manifest` (the build script already hand-writes the GNU resource object). |

## 3.2 System libraries & APIs (not crates)

These are used through the `windows` crate or direct FFI:

| Technology | Location | Why / notes |
| --- | --- | --- |
| **Win32 GDI** (`gdi32`, `user32`) | `gfx.rs`, everywhere | Layered-window DIBs (`UpdateLayeredWindow`), text masks (`TextOutW`), `PrintWindow`, `StretchBlt`, `BitBlt`. |
| **DWM** | `main.rs`, `genie.rs`, `dock.rs`, `gfx.rs` | `DwmFlush` pacing, `DwmaGetCompositionTimingInfo` vblank clock, `DWMWA_CLOAKED`, `DWMWA_EXTENDED_FRAME_BOUNDS`. |
| **Direct3D 11** | `genie_gpu.rs`, `gfx.rs`, `backdrop.rs` | Genie mesh on GPU; texture upload; capture device. |
| **DirectComposition** | `genie_gpu.rs` | Composition swap chain shown without a redirection bitmap. |
| **Windows.Graphics.Capture (WinRT)** | `backdrop.rs` | Per-window live capture for the glass. |
| **WIC** (`windowscodecs`) | `gfx.rs` | Decode PNG/ICO, resize (Fant/HighQualityCubic), write PNG (genie snapshots). |
| **WMI** | `sysctl.rs` | Brightness read (`WmiMonitorBrightness`), fallback write. |
| **Core Audio (MMDevice/IAudioEndpointVolume)** | `sysctl.rs` | Master volume/mute. |
| **WinRT Radio / WiFiAdapter / NetworkInformation / SMTC / Bluetooth** | `sysctl.rs`, `fly_wifi.rs`, `menubar.rs`, `fly_cc.rs`, `widget_data.rs`, `wireless.rs` | Toggles and status reads. |
| **winsqlite3.dll** (loaded at runtime) | `badges.rs` | Read Action Center toast DB (`wpndatabase.db`) without bundling SQLite. |
| **NVML** (`nvml.dll`, loaded at runtime) | `power.rs` | NVIDIA GPU board power. |
| **EMI / RAPL IOCTLs** | `power.rs` | CPU package energy meter (no admin). |
| **HID API / HID++ / XInput / SetupAPI** | `wireless.rs` | Wireless device battery sources. |
| **WinHTTP** (direct FFI) | `claude_oauth.rs` | HTTPS GET (GitHub, Anthropic, Open-Meteo). Chosen over a TLS crate to avoid a big dependency and to use the system proxy. |
| **OLE / IDropTarget** | `dropfiles.rs` | File drag-and-drop onto the dock. |
| **Shell APIs** (`IShellItem`, `IShellLink`, `SHAppBarMessage`, `Shell_NotifyIcon`, `SHFileOperationW`) | `shell.rs`, `taskbar.rs`, `tray.rs` | Icons, shortcuts, AppBars, tray hosting, recycle. |

## 3.3 Runtime & toolchain

- **Rust 2021**, target `x86_64-pc-windows-gnu` (GNU toolchain → no Visual Studio Build Tools, no `vcruntime140.dll` dependency; the exe links the mingw runtime statically enough to ship standalone). CI pins the same toolchain (`.github/workflows/release.yml`).
- **MSVC** is also supported by `build.rs` (it hands the manifest to the linker via `embed-manifest`); releases use GNU.
- **Release profile** (`Cargo.toml`): `opt-level = 3`, `lto = true`, `codegen-units = 1`, `panic = "abort"`, `strip = true` → one ~1.8 MB exe.
- **No async runtime.** Concurrency is OS threads + message queues + channels.
- **No web/UI framework.** UI is hand-drawn with `tiny-skia`.

## 3.4 External services

| Service | Endpoint | When | Data sent | Auth |
| --- | --- | --- | --- | --- |
| GitHub Releases API | `api.github.com/repos/GodrezJr2/MacDock/releases/latest` | Start + every 6 h (if `UpdateCheck`) | Nothing (GET) | none |
| GitHub release download | `github.com/.../releases/download/<tag>/macdock.exe[.sha256]` | Only after user clicks Update | Nothing | none |
| Anthropic usage | `api.anthropic.com/api/oauth/usage` | Opt-in (`ClaudeUsageOAuth`), every 120 s | Claude Code OAuth **bearer token** | OAuth token from `~/.claude/.credentials.json` |
| Open-Meteo (weather widget) | `geocoding-api.open-meteo.com`, `api.open-meteo.com` | Only when a Weather tile exists; ≤ every 30 min/city | The city name you typed + language | none (no key) |

These are the **only** outbound calls. See [10 — Security](./10-security.md) and [07 — Integrations](./07-api-and-integrations.md).

## 3.5 Why not X?

- **No `serde` derive / config crate:** config keys must stay byte-compatible with the earlier C# build (`Config.cs`); hand-mapping (`from_value`/`to_value`) also preserves unknown keys written by newer builds.
- **No `tokio`/`async-std`:** the workload is UI-driven with strict latency requirements; OS threads + messages are simpler and avoid an executor on a `windows_subsystem` app.
- **No `winit`/`egui`:** the app needs *layered*, per-pixel-alpha, no-activate, click-through windows and exact hit-testing — direct Win32 + tiny-skia gives total control (and a tiny binary).
- **No native Skia/Direct2D:** size and build simplicity; the CPU rasterizer is fast enough for the small, mostly-static surfaces, and the heavy full-screen work (genie) is on D3D.
