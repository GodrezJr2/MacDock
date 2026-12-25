# MacDock — Engineering Documentation

> Generated from a full read of the source tree at commit `9c9b51e` (release **0.7.2**).
> All statements reference real files, types and functions. Anything uncertain is called out as an **Assumption**.

MacDock is a macOS-style **dock, menu bar and desktop shell add-on for Windows 11**, written from scratch in Rust on plain Win32 / Direct3D / WinRT. It replaces the Windows taskbar with a dock, adds a top menu bar, a macOS Alt+Tab switcher, Spotlight, Launchpad/Apps, desktop widgets, and a set of taskbar-adjacent extras (battery, Wi-Fi, Control Center, tray, AI-usage meter).

This folder is the official engineering documentation set. Read it in order for onboarding, or jump to a section.

---

## Start here

| Document | Audience | What it covers |
| --- | --- | --- |
| [01 — Executive Summary](./01-executive-summary.md) | Everyone | What MacDock is, why it exists, key tech, top-level architecture, headline risks. |
| [02 — Architecture Overview](./02-architecture.md) | Developers, leads | Architectural style, layers, event/frame loop, threading model, component and sequence diagrams. |
| [03 — Technology Stack](./03-technology-stack.md) | Developers | Every language/framework/library, why it is used, alternatives. |
| [04 — Solution Structure](./04-solution-structure.md) | New developers | Every module, its responsibility, key files, entry points, startup flow. |
| [05 — Core Business Flows](./05-core-flows.md) | Developers | End-to-end traces: startup, dock refresh, glass capture, genie, Alt+Tab, widgets, update, settings. |
| [06 — Data & Configuration](./06-data-and-configuration.md) | Developers, DevOps | Config schema (`config.json`), all persisted files, no database, ER-style diagram. |
| [07 — External API & Integrations](./07-api-and-integrations.md) | Developers, security | Win32/WinRT surfaces, WinHTTP endpoints (GitHub, Anthropic, Open-Meteo), contracts. |
| [08 — UI & Windowing](./08-ui-and-windowing.md) | Frontend/UI developers | Dock, menu bar, flyouts, widgets, switcher, Spotlight, Apps — the "frontend". |
| [09 — Background Services & Threads](./09-background-services.md) | Developers, DevOps | Every thread, timer, worker, queue, retry/restart strategy, concurrency model. |
| [10 — Security Analysis](./10-security.md) | Security, leads | Threat model, secrets, network, impersonation, local storage, recommendations. |
| [11 — Performance Analysis](./11-performance.md) | Developers, leads | Costs, hot paths, memory, bottlenecks, optimization suggestions. |
| [12 — Build & Deployment](./12-build-and-deployment.md) | DevOps | Toolchain, build, release CI, signing, install/uninstall, local setup. |
| [13 — Testing Analysis](./13-testing.md) | Developers, QA | Test inventory (107 tests, 35 ignored), coverage gaps, strategy. |
| [14 — Technical Debt & Recommendations](./14-technical-debt.md) | Leads, maintainers | Code smells, coupling, scalability limits, prioritized refactors. |
| [15 — Code Health Analysis](./15-code-health-analysis.md) | Leads | Dead-code, unused deps, circular dependencies, complex modules, race conditions, hotspots. |
| [16 — Executive Technical Assessment](./16-risk-assessment.md) | Executives, leads | Risk register, maturity assessment, verdict. |

---

## Repository at a glance

| Property | Value |
| --- | --- |
| Language | Rust 2021 (single crate `macdock`) |
| Size | ~27,150 lines across 44 `.rs` files in `src/` |
| Platform | Windows 11 (built/tested on one laptop: 2560×1600 @125 %, NVIDIA GPU) |
| UI stack | Win32 layered windows + `tiny-skia` rasterizer + Direct3D 11 + DirectComposition |
| System APIs | `windows` 0.58 crate (Win32, WinRT, COM, D3D, DirectComposition, WGC) |
| Persistence | JSON files under `%APPDATA%\MacDock` (no database) |
| Output | One self-contained `~1.8 MB` `macdock.exe`, no runtime |
| License | MIT |
| Tests | 107 `#[test]` (35 `#[ignore]`), unit/integration, Windows-desktop dependent |
| CI | GitHub Actions → tag push builds + optional SignPath signing + release |

---

## Golden path in one paragraph

`main.rs` creates the dock window, hides the taskbar, reserves top/bottom screen strips as AppBars, and runs a single UI thread. Every window procedure only **queues** events; `App::handle` processes them, then one frame loop paced by `DwmFlush` draws whatever is moving and sleeps in `GetMessageW` when idle. Heavy work — live glass capture, genie snapshots, Alt+Tab icons, widgets data, battery/NVML, AI-usage log tails, network — runs on dedicated worker threads that post messages back. Configuration lives in `%APPDATA%\MacDock\config.json` and is written atomically.

---

## Conventions used in this documentation

- **DIP** = device-independent pixel; **px** = physical pixel. Monitors are physical rectangles with a per-monitor scale.
- "UI thread" = the process main thread that owns the message loop and the dock/menu-bar/widgets windows.
- File/function references are given as `module.rs:function` (line numbers are approximate, from 0.7.2).
- **Assumption** marks anything not provable from the code alone.
