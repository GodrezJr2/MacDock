# 7. External APIs & Integrations

MacDock has **no server API of its own** and exposes nothing over the network. It is a *client* of operating-system facilities and three HTTPS endpoints. This section documents those contracts.

## 7.1 Operating-system integration surfaces

These are not "endpoints" but are the real integration contracts MacDock depends on. Each entry names the module that owns it.

| Surface | API | Module(s) | Notes / failure modes |
| --- | --- | --- | --- |
| Window enumeration & identity | `EnumWindows`, `GetWindowLongPtr`, `DwmGetWindowAttribute`, `SHGetPropertyStoreForWindow`, `GetApplicationUserModelId` | `shell.rs` | Windows are "apps" by a documented rule set (see below). |
| Shell icons | `SHCreateItemFromParsingName`, `IExtractIconW`, `IShellItemImageFactory`, `SHDefExtractIconW` | `shell.rs`, `tile.rs` | Falls back through resource icon → shell image factory → file stem. |
| Shortcuts / AUMIDs | `IShellLinkW`, `IPropertyStore` (`PKEY_AppUserModel_ID`, `PKEY_Link_TargetParsingPath`) | `shell.rs` | Resolves `.lnk`, packaged apps, Chromium `--profile-directory`. |
| Launch / activate | `ShellExecuteW`, `IApplicationActivationManager::ActivateForFile`, `SetForegroundWindow` + `AttachThreadInput` | `shell.rs`, `dropfiles.rs` | Escalation chain for focus; unhandled extensions → Notepad. |
| AppBars | `SHAppBarMessage` (`ABM_NEW/QUERYPOS/SETPOS/REMOVE/SETSTATE/GETSTATE`) | `dock.rs`, `menubar.rs`, `taskbar.rs` | Validated against Explorer's real `Shell_TrayWnd`. |
| Taskbar hide | `ShowWindowAsync`, `SetWinEventHook(EVENT_OBJECT_SHOW)` | `taskbar.rs` | Kept hidden across Explorer re-shows; restored on quit/panic/`WM_ENDSESSION`. |
| Notification area | `Shell_NotifyIcon` packet parsing via `WM_COPYDATA`, `TaskbarCreated` | `tray.rs` | Temporary `Shell_TrayWnd` replacement. |
| File drag & drop | OLE `IDropTarget`, `CF_HDROP`, `SHFileOperationW` | `dropfiles.rs` | Recycle = undoable delete. |
| DWM timing | `DwmGetCompositionTimingInfo`, `DwmFlush` | `main.rs`, `genie.rs` | Vblank-aligned animation. |
| Graphics capture | Windows.Graphics.Capture (`CreateForWindow`, `Direct3D11CaptureFramePool`) | `backdrop.rs` | Borderless requested; Win10 disables live glass. |
| Direct3D / DirectComposition | `D3D11CreateDevice`, `D3DCompile`, `CreateSwapChainForComposition`, `DComp` | `genie_gpu.rs`, `gfx.rs` | Shared device for genie + lens; separate device for capture. |
| WIC | `IWICImagingFactory`, decoders, scalers, PNG encoder | `gfx.rs` | ICO frame selection, PNG round-trip tests. |
| Battery / power | `GetSystemPowerStatus`, `IOCTL_QUERY_STATUS` (`\\.\` battery), EMI v2 IOCTLs, `nvml.dll` | `power.rs` | Measured vs estimated; rest learned. |
| Wireless batteries | HID, HID++ 2.0, vendor 2.4 GHz, XInput, Bluetooth PnP properties | `wireless.rs` | Five sources; 60/120 s cadence. |
| System toggles | Core Audio `IAudioEndpointVolume`, `\\.\LCD` brightness IOCTL, WMI `WmiMonitorBrightness(Methods)`, WinRT `Radio`, `powrprof` overlay schemes, registry dark-mode | `sysctl.rs` | Slow calls from workers. |
| Media (SMTC) | `GlobalSystemMediaTransportControlsSessionManager` | `fly_cc.rs`, `widget_data.rs` | Now playing + commands. |
| Network status | WinRT `NetworkInformation`/`ConnectionProfile` | `menubar.rs` | `net-watch` thread every 5 s. |
| Wi-Fi | WinRT `WiFiAdapter` + `Radio` + `PasswordCredential` | `fly_wifi.rs` | Scan, join with password. |
| Toast database | `winsqlite3.dll` (runtime `LoadLibrary`) | `badges.rs` | Read `wpndatabase.db` read-only. |
| OAuth login (Claude) | reads `~/.claude/.credentials.json` | `claude_oauth.rs` | Token only sent to Anthropic; never refreshed. |
| AI logs | `~/.claude/projects/**/*.jsonl`, `~/.codex/sessions/**/*.jsonl`, `~/.codex/session_index.jsonl` | `ai_usage.rs` | Local only. |

### 7.1.1 Window-is-an-app rule (the central OS contract)

`Shell::app_windows` (`shell.rs:341`) includes a top-level window only if **all** hold:
1. `IsWindowVisible`;
2. it is `WS_EX_APPWINDOW` **or** (not `WS_EX_TOOLWINDOW` and no owner);
3. not `DWMWA_CLOAKED`;
4. non-empty title;
5. class is not `Progman`, `WorkerW`, `Shell_TrayWnd`, `Shell_SecondaryTrayWnd`, `Windows.UI.Core.CoreWindow`;
6. not owned by MacDock.

For `ApplicationFrameWindow` (UWP host), it finds the hosted child app in a different process. Identity is cached (`Shell::identity`) with a 5 s re-ask after the window is 6 s old, never while `IsHungAppWindow`.

## 7.2 GitHub releases API

| Field | Value |
| --- | --- |
| Endpoint (check) | `GET https://api.github.com/repos/GodrezJr2/MacDock/releases/latest` |
| Endpoint (download) | `https://github.com/GodrezJr2/MacDock/releases/download/{tag}/macdock.exe` and `…/macdock.exe.sha256` |
| When | Check at start (after 20 s) and every 6 h if `UpdateCheck`; download only on explicit user click. |
| Request headers | `Accept: application/vnd.github+json` (via shared WinHTTP `get_bytes`) |
| Response used | `tag_name`, `html_url` |
| Version compare | numeric dotted compare against `CARGO_PKG_VERSION` (`update::parse/newer`) |
| Limits | exe ≤ 64 MiB, checksum ≤ 4 KiB; 10 s connect/send/receive timeouts |
| Verification | SHA-256 of the exe must equal the `.sha256`; exe ≥ 64 KiB and starts with `MZ` |

Example check response (abridged):

```json
{ "tag_name": "v0.7.2", "html_url": "https://github.com/GodrezJr2/MacDock/releases/tag/v0.7.2", "prerelease": false }
```

## 7.3 Anthropic usage API (opt-in)

| Field | Value |
| --- | --- |
| Endpoint | `GET https://api.anthropic.com/api/oauth/usage` |
| Enabled by | `ClaudeUsageOAuth: true` (default false) |
| Auth | `Authorization: Bearer <accessToken>` from `~/.claude/.credentials.json` (`claudeAiOauth.accessToken`) |
| Extra header | `anthropic-beta: oauth-2025-04-20` |
| Cadence | every 120 s (600 s after an error) |
| Response used | `five_hour` (label "5-hour", 300 min), `seven_day` ("Weekly", 10080 min), `seven_day_opus`, `seven_day_sonnet`; each `utilization` + `resets_at` |
| Token lifecycle | **never refreshed or persisted** by MacDock (refreshing would rotate Claude Code's refresh token); expired token → error until Claude Code renews |
| Errors | 401/403 → "login rejected"; 429 → "rate limited"; else status text; token never included in messages |

Example (illustrative shape, not a live capture):

```json
{ "five_hour": { "utilization": 42.5, "resets_at": "2026-12-11T20:00:00Z" },
  "seven_day": { "utilization": 18.0, "resets_at": "2026-12-15T00:00:00Z" } }
```

## 7.4 Open-Meteo (weather widget)

| Field | Value |
| --- | --- |
| Geocoding | `GET https://geocoding-api.open-meteo.com/v1/search?...` |
| Forecast | `GET https://api.open-meteo.com/v1/forecast?...` (current + hourly + daily) |
| When | Only if a Weather tile exists; ≤ every 30 min per city (5 min after error) |
| Data sent | the city name typed + language |
| Auth | none |
| Parsing | WMO weather code → label + picture; next-rain scan (≥50 % probability and code ≥51 or ≥0.2 mm) |

## 7.5 Shared HTTP client contract

All outbound calls go through `claude_oauth::get`/`get_bytes`:

- `WinHttpOpen(WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY)` → uses the **system proxy**.
- Four 10 s timeouts (resolve, connect, send, receive), port 443, `WINHTTP_FLAG_SECURE`.
- Redirects followed by WinHTTP automatically.
- Body caps: 1 MiB generic, 4 KiB checksum, 64 MiB binary; read in 8 KiB chunks.
- No retries at the HTTP layer (callers decide cadence).

## 7.6 Error-response conventions

There is no wire-level error schema. Internally, failures are surfaced as `Result<String, (String, String, String)>` style messages (update) or human strings (weather/Claude) and rendered in the relevant panel; all are **fail-soft** (the feature shows "—"/a note; the app never crashes on a network error).

## 7.7 What MacDock never does

- No inbound listening socket.
- No telemetry, crash reporting or analytics.
- No account or cloud sync.
- No background upload of local logs, window titles, or settings.

See [10 — Security](./10-security.md) for the threat model around these integrations.
