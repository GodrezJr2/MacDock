# 10. Security Analysis

MacDock is a **local desktop application**. It has no server, no authentication/authorization of users, no multi-tenant data and no inbound network surface. The relevant security questions are: what privileges does it hold, what secrets does it touch, what can it reach over the network, and what could an attacker exploit locally.

## 10.1 Threat model summary

| Asset | Exposure | Mitigation |
| --- | --- | --- |
| User's desktop/session | Runs as the user, same integrity by default | No elevation requested; refuses low integrity gracefully |
| Claude Code OAuth token | Read from `~/.claude/.credentials.json` | Only sent to `api.anthropic.com`; never persisted/refreshed; not logged/echoed |
| Wi-Fi password | Typed in Wi-Fi flyout | Held in a `String` for the panel's lifetime; sent via `WinRT PasswordCredential` |
| Notification/other app data | Toast DB read read-only; tray icons relayed | No exfiltration; local only |
| Self-update binary | Downloaded from GitHub | SHA-256 + size + `MZ` check; optional code signing |
| Settings | `config.json` | Plain text, user-owned; no secrets stored |

## 10.2 Authentication & authorization

- **None at the app level** — it is a single-user desktop tool. Windows session integrity is the authorization boundary.
- **Low-integrity guard**: if the exe/process is below medium integrity (Low Mandatory Label), it shows a warning and cannot reserve AppBars or write `%APPDATA%`. It does not attempt to elevate.
- **Elevated windows**: the dock can *restore* Administrator windows (uses `WM_SYSCOMMAND SC_RESTORE` fallback, and does not require elevation itself). It never requests UAC elevation.
- **Claude usage**: uses Claude Code's *existing* OAuth login; MacDock does not create or refresh credentials.

## 10.3 Token & secret handling

| Secret | Where read | Lifetime | Zeroized? | Notes |
| --- | --- | --- | --- | --- |
| Claude OAuth `accessToken` | `~/.claude/.credentials.json` (`claude_oauth::fetch`) | Duration of the HTTPS request | No | Passed in a WinHTTP header (UTF-16 buffer); never written by MacDock; expiry checked via `expiresAt` |
| Wi-Fi password | User input (`fly_wifi`) | While the Wi-Fi flyout is open | No (`std::mem::take`, not zeroized) | Submitted via `PasswordCredential::SetPassword` on an MTA worker |
| Update checksum | GitHub download | Transient | n/a | Public data |

Recommendations: consider zeroizing password/token buffers after use; never include secrets in error strings (already the case today).

## 10.4 Network security

- **Outbound only**; WinHTTP with `WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY` (honours system proxy) and `WINHTTP_FLAG_SECURE` (TLS 443). Four 10 s timeouts; response size caps.
- **Clearly scoped calls**: GitHub (check/download), Anthropic (opt-in), Open-Meteo (weather widget only). Documented in README "Privacy".
- **No telemetry/analytics**; no automatic upload of anything else.
- **DNS/URL construction**: hosts and paths are constants; only the weather **city** is user-supplied and is percent-encoded (`widget_data::enc`). No URL is taken from a response and fetched (no SSRF).

## 10.5 Self-update

Flow (`update.rs`):
1. fetch latest release metadata;
2. on user confirmation, download `macdock.exe` and `macdock.exe.sha256`;
3. verify **SHA-256**, size ≥ 64 KiB, and `MZ` magic;
4. write `.update-new`, rename running exe → `.update-old`, rename new → exe; on failure roll back.

Residual risks:
- **Checksum shares a channel with the binary**: both come from the same release/CDN, so a compromise of the release assets yields a matching checksum. **Code signing (SignPath, optional)** is the real integrity anchor when enabled; the app itself does **not** verify Authenticode before swapping.
- **Write access next to the exe required** for the rename swap; if the folder is protected, update fails and points to manual download.
- The CI signs only once `SIGNPATH_RELEASE` is on; manual runs always sign (see [12](./12-build-and-deployment.md)).

Recommendation: verify the downloaded exe's Authenticode signature (WinVerifyTrust) when a signature is present, and treat unsigned builds as requiring explicit confirmation.

## 10.6 Local storage security

- `config.json`, logs and text files are plain files in the user's own `%APPDATA%`/`%LOCALAPPDATA%` (per-user ACLs). No secrets stored.
- **No registry writes** except the optional **Run** login entry (and clearing Task Manager's StartupApproved "off" byte for `heal_login`).
- **No services, drivers, scheduled tasks** installed.
- Panic/hang logs may contain window class names and module offsets (e.g. `winhttp+0x…`) — useful for support, not sensitive beyond normal desktop metadata.

## 10.7 Shell impersonation: the `Shell_TrayWnd` host

While the `^` tray flyout is open, `tray.rs` creates a window whose **class is literally `Shell_TrayWnd`** and keeps it topmost. Implications:

- Any process can send it tray-icon `WM_COPYDATA` while it is open; MacDock parses those buffers with bounds-checked helpers (`wstr`, `u32_at`, `guid_at`).
- Non-icon `WM_COPYDATA` (AppBar messages) is forwarded to Explorer with a 200 ms `SMTO_ABORTIFHUNG`.
- `taskbar::appbar_message` validates the first `Shell_TrayWnd` is Explorer's real shell PID **or** MacDock's own validated host, so AppBar calls do not get hijacked by a random look-alike.
- Scope is bounded (only while the flyout is open) to avoid crashing WinUI apps that assume the shell is standard.

This is a necessary, deliberate technique to surface notification icons when the real taskbar is hidden; it is documented in the README's "Known limits".

## 10.8 Input hooks

- `WH_KEYBOARD_LL` (switcher, winkey) and `WH_MOUSE_LL` (genie) run on **dedicated threads that do minimal work**, to stay within Windows' hook timeout.
- `winkey` never swallows keys (fails safe). `switcher` swallows only its own keys while active, with a poll fallback for a missed Alt release. `genie`'s mouse hook only *pre-arms* an animation; it does not block input.
- Hooks are per-process installs, not global injection of code into other processes.

## 10.9 Cross-process interactions

- `Shell::activate` may `AttachThreadInput` and inject an empty `SendInput` to satisfy foreground rules; guarded by `IsHungAppWindow` to avoid waiting on hung apps.
- `tray::send_mouse` calls `AllowSetForegroundWindow(pid)` so a tray app can come forward when its icon is clicked — a scoped grant to the icon's owner.
- `SHFileOperationW` (recycle) and `ShellExecuteW` (open) are standard shell operations with their normal prompts.

## 10.10 SQL injection / data access

- **No SQL is issued by MacDock except two fixed, parameterless queries** read from the Windows toast database (`badges.rs`) over `winsqlite3.dll`, opened **read-only** with a 200 ms busy timeout. There is no user input in the query. No injection surface.
- No file paths from untrusted input are executed; picked icons are user-chosen files decoded via WIC.
- `config::save_key`/`save` write JSON only.

## 10.11 Sensitive data exposure

- The Wi-Fi flyout shows the password field only after a join failure; it is never logged.
- AI usage reads local agent logs; it computes token counts and metadata (title/project/model/branch) and **does not transmit** them.
- Window titles and process names are used locally for the menu bar/dock; not transmitted.

## 10.12 Recommendations (prioritized)

1. **Verify Authenticode** on downloaded updates when signed; keep the SHA-256 check as defence in depth. (High)
2. **Zeroize** Wi-Fi password and OAuth token buffers after use. (Medium)
3. **Fuzz** the tray `WM_COPYDATA` parser and the genie/window-rect parsers. (Medium)
4. **Cap and sanitize** file paths in drag-and-drop before passing to `ShellExecute`/`ActivateForFile` (currently they are used as user-provided drag data, which is expected). (Low)
5. Keep the `Shell_TrayWnd` host scoped and audited; document it as a known compatibility technique. (Info)
6. Add a privacy note in-app (first run) mirroring README "Privacy". (Low)
