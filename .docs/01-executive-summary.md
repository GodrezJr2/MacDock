# 1. Executive Summary

## What the system does

MacDock turns Windows 11 into a macOS-like desktop. While it runs it **hides the Windows taskbar** and provides:

- **A dock** at the bottom — magnifying icons, launch/attention bounces, running dots, unread badges, hover labels, drag-to-reorder, right-click menus, drag-and-drop of files onto apps (or the Trash), a Downloads stack, a Batteries tile, recent apps, and a **"Liquid Glass"** plate that shows the real windows behind it through a lens-like refraction.
- **A menu bar** at the top — the active app's name, generic File/Edit/View/Window/Help menus that send real shortcuts, and status extras: tray icons, battery with power breakdown, Wi-Fi, Spotlight search, **Control Center**, a clock/calendar, and an **AI-usage meter** for Claude Code / Codex.
- **A genie minimize/restore animation** — windows are snapshotted and bent into their dock icon on the GPU.
- **A macOS Alt+Tab switcher** — one icon per app, most-recent-first, on frosted glass, on its own thread with a low-level keyboard hook.
- **Spotlight** (Alt+Space or the magnifier) — calculator, apps, Windows settings pages, recent files, web search.
- **Launchpad / Apps window** — every installed app, searchable, categorised.
- **Desktop widgets** — twelve kinds (clocks, date, calendar, battery, system, countdown, now-playing, AI usage, notes, tasks, weather) arranged on a grid.
- **A Settings window** — every option, applied live, English / Indonesian / Simplified Chinese.

## Main business purpose

MacDock is an **open-source (MIT) desktop-shell replacement / customization** for power users who prefer the macOS interaction model on Windows. It is distributed as a single signed `macdock.exe` with **no installer, no service, no driver and no registry footprint** beyond an optional login entry. There is no account, no telemetry, and the only network calls are opt-out-able and narrow (see *Privacy*).

It is not a business/data-processing system: it has **no database, no backend, no multi-tenancy and no API server**. Its "business logic" is desktop integration, rendering, window management and animation.

## Key technologies

| Area | Choice |
| --- | --- |
| Language | Rust 2021, GNU toolchain (`stable-x86_64-pc-windows-gnu`) |
| Windowing | Plain Win32 layered windows (`UpdateLayeredWindow`), AppBars |
| 2D rendering | `tiny-skia` (CPU rasterizer), premultiplied BGRA |
| GPU | Direct3D 11 + DirectComposition (genie), Windows.Graphics.Capture (live glass) |
| System access | `windows` 0.58 crate: Win32, WinRT, COM/OLE, WMI, NVML via FFI |
| Persistence | `serde_json` files under `%APPDATA%\MacDock` |
| HTTP | WinHTTP via FFI (`claude_oauth::get_bytes`) |

## High-level architecture

MacDock is a **single-process, event-driven, message-loop desktop application** built around three ideas:

1. **Queue-then-handle.** Window procedures never mutate state; they push an `Ev` into a thread-local queue. `App::handle` drains the queue on the UI thread, keeping re-entrant Win32 calls out of render state.
2. **One paced frame loop.** When anything is animating, the loop calls `DwmFlush()` once per display refresh and draws; when nothing moves it blocks in `GetMessageW` (≈0 % idle CPU).
3. **Offload anything that blocks.** Capture, snapshotting, icon extraction, WinRT/WMI/network/battery reads run on dedicated worker threads that post messages (`WM_*`) or events back to the UI thread.

```mermaid
flowchart TB
    subgraph UI["UI thread (main.rs)"]
        Loop["message loop + DwmFlush frame loop"]
        App["App::handle"]
        Dock["Dock (primary + secondary)"]
        Bar["MenuBar"]
        Fly["Flyout / Settings / Spotlight / Apps"]
        Widgets["Desktop widgets window"]
        Genie["Genie orchestrator"]
    end
    subgraph Workers["Background threads (post back)"]
        Cap["glass-capture + capture-close"]
        Snap["snapshot / genie-restore"]
        Hook["mouse-hook / keyboard hooks"]
        Fan["fan / snow / switcher / winkey"]
        Data["launchpad / widget-media / widget-weather / recent"]
        Net["ai-usage / update / net-watch / wireless"]
        Toast["toasts"]
        Hang["hang-watch"]
    end
    Loop --> App --> Dock & Bar & Fly & Widgets & Genie
    Workers -- "PostMessage(WM_*)" --> Loop
    UI -- "mpsc Job / AtomicGen" --> Workers
```

See [02 — Architecture](./02-architecture.md) for the full treatment, diagrams and layer responsibilities.

## Maturity snapshot

- **Strengths:** disciplined threading model, extensive low-level engineering, atomic config writes, self-healing capture pipeline, hang watchdog, defensive fallbacks (CPU genie when GPU fails, wallpaper glass when capture fails), a real (if desktop-bound) test suite, reproducible release pipeline with checksum and optional signing.
- **Constraints:** Windows-11-only, single-crate monolith (~27 k lines), one primary menu bar, some deliberate resource leaks on capture restarts, blocking calls remain on the UI thread in a few paths (downloads listing, genie snapshot from dock, on-demand Wi-Fi/Bluetooth reads), and several settings require a restart.
- **Security posture:** good for a local desktop tool — no telemetry, narrow opt-in network, token never persisted/refreshed, checksum-verified self-update — with documented residual risks (checksum shares a channel with the binary, `Shell_TrayWnd` impersonation while the tray flyout is open, Wi-Fi password held in memory unzeroized).

Full verdict in [16 — Executive Technical Assessment](./16-risk-assessment.md).

## Documentation map

Proceed to [02 — Architecture Overview](./02-architecture.md), then [04 — Solution Structure](./04-solution-structure.md) for a file-by-file map. `INDEX.md` links everything.
