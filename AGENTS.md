# AGENTS.md

MacDock 0.8.2 is a macOS-style dock and menu bar for Windows 11, written in Rust on plain Win32. One binary, no runtime. It hides the Windows taskbar while it runs.

This checkout is Ubuntu on WSL2. WSL compiles the exe. The process runs on the Windows desktop.

## Hard constraints

- Windows 11 x64 only. There is no Linux, macOS, or WSLg target. Do not add `#[cfg(target_os = "linux")]` or a Linux build.
- Releases use the GNU toolchain (`x86_64-pc-windows-gnu`) so the exe does not need Visual Studio or `vcruntime140.dll`. Keep that. `build.rs` embeds the manifest and `VERSIONINFO` itself on that target.
- Do not commit a repo `.cargo/config.toml`. A MinGW `linker` setting there breaks the Windows GNU toolchain and CI.
- One instance. The mutex is `MacDock.Singleton`. A second launch exits immediately.
- While it runs, `HideTaskbar` (default on) hides Explorer's taskbar. Quit restores it. If the process is killed, the taskbar stays hidden until `macdock.exe --restore`.
- Quit calls `TerminateProcess` after its own cleanup. Returning from `main` lets a graphics driver's `DLL_PROCESS_DETACH` spin and hold the mutex. Leave that exit path in place.
- Config is `%APPDATA%\MacDock\config.json`, shared with the old C# build (same PascalCase keys). Unknown keys live in `Config.extra` and must survive a save.
- Under `cfg!(test)`, config and logs go to a temp dir `macdock-test-<pid>`, so a test run does not overwrite a live config.
- No telemetry. Network is limited to the GitHub update check, optional Open-Meteo weather, and optional Anthropic usage when `ClaudeUsageOAuth` is on.

## Build and run from WSL

Linux host toolchain, Windows target. Do not `rustup default stable-x86_64-pc-windows-gnu` inside Ubuntu.

```bash
sudo apt install -y gcc-mingw-w64-x86-64
rustup target add x86_64-pc-windows-gnu
```

`~/.cargo/config.toml` (user config only):

```toml
[target.x86_64-pc-windows-gnu]
linker = "x86_64-w64-mingw32-gcc"
```

```bash
cargo build --release --locked --target x86_64-pc-windows-gnu
./target/x86_64-pc-windows-gnu/release/macdock.exe
```

WSL starts that exe on the Windows desktop. Copy it to `%LOCALAPPDATA%\Programs\MacDock` before turning on **Open MacDock at Login**. A `\\wsl$\` path is a poor login target.

On Windows itself the README's PowerShell steps apply: `rustup default stable-x86_64-pc-windows-gnu`, then `cargo build --release` and `.\target\release\macdock.exe`.

`cargo test --locked --target x86_64-pc-windows-gnu` runs the test exe on Windows. Ignored tests need a live desktop, a second monitor, or real hardware. Logic tests still link Win32 because they live in the binary crate.

Other flags: `--settings` opens Settings, `--restart` waits for the previous process to drop the mutex (used by the updater).

## Architecture

`src/main.rs` is the only crate root. There is no `lib.rs`.

Window procedures only queue `Ev` values. `App::handle` drains that queue on one UI thread. While something is animating, the loop draws a frame and paces it with `DwmFlush`. When nothing is moving it sleeps in `GetMessageW`. Do not draw or call Win32 UI from a background thread. Background work (capture, badges, AI logs, updates, power) posts back onto this queue.

`App` owns the primary dock, secondary docks, the genie, the menu bar, and open flyouts.

`DockPosition` is `left`, `bottom`, or `right` (default `bottom`). The menu bar stays on top. A bottom dock is on the primary monitor, and on the others when `SecondaryDocks` is on. A left dock is only on the leftmost monitor, a right dock only on the rightmost (`display::home`). Along the edge is order, separators, drag, and magnification distance. Toward the screen is thickness and growth: left grows in +X, right in −X, bottom in −Y. Running dots stay on the screen-edge side. Context menus, the window fan, and the preview row open inward. The genie pours from the dock edge (`Pour::Left`, `Pour::Right`, `Pour::Down`).

Auto-hide slides the bitmap, not the window: bottom +Y, left −X, right +X. The glass-layer cache key must keep negative coordinates. Casting them with `as u32` collapses every position past the left edge to 0, and the plate stops while the icons keep sliding.

A side dock's wireless-battery tile is one square on the dock's own glass (`wireless::square`). The bottom dock keeps the wide chip. End padding on a vertical plate is the corner radius, so the last icon stays inside the cap.

Paint is software (`tiny-skia`) into layered windows, plus one shared Direct3D 11 device for live glass and the GPU genie. Live glass uses Windows.Graphics.Capture (`backdrop.rs`). The genie mesh is Direct3D 11 + DirectComposition (`genie_gpu.rs`).

## Where to change things

| Area | Files |
| --- | --- |
| Dock, magnification, pins, trash, AppBar | `src/dock.rs` |
| Menu bar, app menus, login Run key | `src/menubar.rs` |
| Flyout shell | `src/flyout.rs` |
| Control Center, Wi-Fi, battery, calendar, tray, AI, widgets | `src/fly_cc.rs`, `fly_wifi.rs`, `fly_battery.rs`, `fly_cal.rs`, `fly_tray.rs`, `fly_ai.rs`, `fly_widgets.rs` |
| Settings window | `src/fly_settings.rs` (`Change` is applied on the UI thread) |
| Genie | `src/genie.rs`, `src/genie_gpu.rs` |
| Live glass | `src/backdrop.rs` |
| Icons, layered windows, squircle tiles | `src/gfx.rs`, `src/tile.rs` |
| Launch, windows, `.lnk`, AppsFolder | `src/shell.rs` |
| Hide and restore the Explorer taskbar | `src/taskbar.rs` |
| Config load/save | `src/config.rs` |
| Monitors and DPI | `src/display.rs` |
| Alt+Tab, Alt+`, Win key | `src/switcher.rs`, `src/winkey.rs` |
| Window fan and live preview row | `src/fan.rs`, `src/picker.rs` |
| Apps window, Launchpad, Spotlight | `src/apps.rs`, `src/launchpad.rs`, `src/spotlight.rs` |
| Desktop widgets | `src/widgets.rs`, `src/widget_cfg.rs`, `src/widget_data.rs` |
| Power, radios, volume, Bluetooth batteries | `src/power.rs`, `src/sysctl.rs`, `src/wireless.rs` |
| Unread badges (`winsqlite3.dll`) | `src/badges.rs` |
| Strings | `src/i18n.rs` |
| Self-update | `src/update.rs` |
| UI-thread watchdog | `src/hang.rs` |

## Adding a setting

1. Add the field on `Config` in `src/config.rs`, with a default in `from_value` and a PascalCase key in `to_value`.
2. Clamp numbers to the ranges next to `ICON_SIZE` / `MAGNIFY` / the other consts.
3. Surface it in `src/fly_settings.rs` and handle the new `Change` in `App::handle`.
4. Add the English string to `src/i18n.rs` for `id` and `zh`. `t("English")` looks the string up; English is the key, and a missing translation falls back to English.
5. Note it under `## [Unreleased]` in `CHANGELOG.md`. A release tag must match `version` in `Cargo.toml`. The release workflow refuses a tag whose section is missing.

Do not drop unknown JSON keys. `extra` is how an older build avoids wiping settings written by a newer one.

## Adding UI copy

User-visible text goes through `i18n::t` or `i18n::fmt`. Languages are `auto`, `en`, `id`, and `zh-CN`. Add the Indonesian and Chinese entries in the same change as the English string.

## Tests

`#[cfg(test)]` modules sit inside the binary. `tests/fixtures/icon-sizes.ico` is the only fixture. Prefer a pure test next to the logic you changed. Mark a test `#[ignore]` when it needs a live desktop, a second monitor, Wi-Fi, or real Claude/Codex logs, and say why.

## Style

Match the file you are editing. Module docs are short `//!` comments that say what the file does. Comments explain a Win32 constraint or a bug that already happened, not the next line of code. Keep changes local to the feature. The release profile is `opt-level = 3`, LTO, `panic = "abort"`, `strip = true`.
