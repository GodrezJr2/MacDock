# 12. Build & Deployment

MacDock ships as **one self-contained Windows executable** with no installer, runtime, service or driver. This section covers the toolchain, the build, CI, signing and install/uninstall.

## 12.1 Runtime requirements

| Requirement | Value |
| --- | --- |
| OS | Windows 11 (README; Windows 10 partially guarded — live glass disabled) |
| Architecture | x86_64 |
| Runtime | None (no .NET, no VC++ redist with the GNU target) |
| Privileges | Standard user (no elevation) |
| Screen | Built/tested on one laptop: 2560×1600 @125 %, NVIDIA GPU (assumption: other GPUs untested) |
| Disk | ~1.8 MB exe + small JSON/logs in `%APPDATA%`/`%LOCALAPPDATA%` |

## 12.2 Local development setup (from README)

1. Install Rust from <https://rustup.rs>.
2. Switch to the GNU toolchain (no Visual Studio Build Tools needed):
   ```powershell
   rustup default stable-x86_64-pc-windows-gnu
   ```
3. Clone and build:
   ```powershell
   git clone https://github.com/GodrezJr2/MacDock.git
   cd MacDock
   cargo build --release
   .\target\release\macdock.exe
   ```
The first build is slow (dependencies compile). The result is one exe you can copy anywhere.

> Building on MSVC also works: `build.rs` hands the manifest to the linker via `embed-manifest` for non-GNU targets. Releases use GNU.

## 12.3 Build script (`build.rs`)

- On Windows only, embeds an application manifest (`embed_manifest::new_manifest("MacDock").dpi_awareness(PerMonitorV2)`) so the app is treated as modern (Windows 10+, comctl32 v6, per-monitor DPI v2) — without it the shell returns a generic icon for packaged apps.
- On the **GNU** target it **hand-writes a COFF `.rsrc` object** containing `RT_VERSION` (name, publisher, version, copyright — "Properties → Details") and `RT_MANIFEST` (language 1033), then links it via `cargo:rustc-link-arg-bins`. This avoids `windres`/`rc.exe` and reduces antivirus false positives (issue #8).
- Timestamp is 0 (reproducible builds).

## 12.4 Release profile (`Cargo.toml`)

```toml
[profile.release]
opt-level = 3
lto = true
codegen-units = 1
panic = "abort"
strip = true
```

Result: an optimized, LTO, single-codegen-unit, stripped binary (~1.8 MB). `panic = "abort"` means the panic hook still runs (it is set via `std::panic::set_hook` before abort) to write `panic.log` and restore the taskbar.

## 12.5 CI/CD (`.github/workflows/release.yml`)

Triggered by a **tag push `v*`** or a manual `workflow_dispatch`.

```mermaid
flowchart LR
    Tag["push tag v*"] --> Checkout
    Checkout --> Rust["install GNU toolchain + cache"]
    Rust --> Verify{"tag == Cargo.toml version? CHANGELOG section exists?"}
    Verify -->|no| Fail
    Verify -->|yes| Build["cargo build --release --locked"]
    Build --> Sign{"SignPath configured\n& (manual or SIGNPATH_RELEASE=on)?"}
    Sign -->|yes| Upload["upload unsigned artifact"] --> SignReq["SignPath signing request (manual approval)"] --> Signed["use signed exe + verify Authenticode"]
    Sign -->|no| Checksum
    Signed --> Checksum
    Checksum --> SHA["write macdock.exe.sha256 (LF)"]
    SHA --> Publish["gh release create (notes from CHANGELOG)"]
```

Details:
- **Version/tag guard**: fails early if the tag does not match `Cargo.toml` and if `CHANGELOG.md` has no section for it (`tools/release-notes.ps1`).
- **Signing**: free code signing via **SignPath Foundation**. Each request waits for manual approval on signpath.io. Tag releases sign only once repo variable `SIGNPATH_RELEASE` is `'on'`; manual runs always sign (to test the setup). If `SIGNPATH_ORGANIZATION_ID` is unset, releases ship unsigned.
- **Checksum**: `macdock.exe.sha256`, lowercase hex, LF line ending so `sha256sum -c` reads it.
- **Release notes**: the version's `CHANGELOG.md` section + a "Full diff" link + an install footer.

### Gitea mirror
`tools/mirror-release.sh` copies a GitHub release (notes + exe + checksum) to a self-hosted Gitea. It polls the GitHub download URL (not the rate-limited API) for up to 20 minutes, verifies the checksum, and creates/updates the Gitea release and assets. `NO_SHA_OK=1` handles old releases without a checksum.

## 12.6 Versioning

- **SemVer**, single source of truth = `Cargo.toml` `version` (0.7.2). Tags are `vX.Y.Z`.
- `CHANGELOG.md` (Keep a Changelog format) is the release-notes source.
- `update.rs` compares `CARGO_PKG_VERSION` to the latest release tag numerically.

## 12.7 Installation

- **Download** `macdock.exe` from the latest GitHub release and run it. No installer.
- Optionally enable **Open MacDock at Login** (menu bar logo menu) → writes an `HKCU\…\Run` entry; `menubar::heal_login` repairs it if macdock.exe moved or Task Manager disabled it.
- MacDock **hides the Windows taskbar** while running and restores it on quit.

## 12.8 Uninstallation

1. Quit MacDock (taskbar returns).
2. Turn off **Open MacDock at Login** if enabled.
3. Delete `macdock.exe` and the `%APPDATA%\MacDock` folder.

No services, drivers, or registry keys beyond the optional login entry.

## 12.9 Recovery procedures

| Problem | Fix |
| --- | --- |
| Killed while taskbar hidden | Run `macdock.exe --restore` (restores taskbar + Windows minimize animation). |
| Won't start (another copy stuck) | Singleton uses ownership; a stuck copy is expected to be replaced on Windows restart. Use `--restart` path if launched from the app. |
| Update failed | `.update-old` / manual download from the release page; the app offers the page on failure. |
| Crash | `%APPDATA%\MacDock\panic.log` (with backtrace); taskbar restored by panic hook. |
| Freeze / "not responding" | `%APPDATA%\MacDock\hang.log` (breadcrumbs + stack samples). |
| Missing taskbar after force-kill | `--restore`. |

## 12.10 Configuration & environment

- **Configuration file**: `%APPDATA%\MacDock\config.json` (created on first run; see [06](./06-data-and-configuration.md)).
- **Environment variables consumed**: `%APPDATA%`, `%LOCALAPPDATA%`, `%USERPROFILE%`, `CLAUDE_CONFIG_DIR`, `CODEX_HOME` (agent log locations). No MacDock-specific env vars.
- **No secrets in env**.
- **CI secrets/vars**: `SIGNPATH_API_TOKEN` (secret), `SIGNPATH_ORGANIZATION_ID`, optional `SIGNPATH_PROJECT_SLUG`, `SIGNPATH_POLICY_SLUG`, `SIGNPATH_RELEASE` (variables); `GITEA_TOKEN` for the mirror script.

## 12.11 Deployment assumptions & risks

- **Single-maintainer project** (README credits @GodrezJr2); CI is minimal (build/sign/release, no test job — see [13](./13-testing.md)).
- **No rollback channel** beyond re-downloading an older release; the app keeps no previous version except `.update-old` until the next start.
- **Unsigned builds exist** until SignPath is fully enabled; users should verify the published SHA-256.
