//! Claude's real 5-hour / weekly limits (opt-in, `ClaudeUsageOAuth` in config.json).
//!
//! Claude Code keeps its OAuth login in `%USERPROFILE%\.claude\.credentials.json`; the same token can read
//! `GET https://api.anthropic.com/api/oauth/usage` (what Claude Code's own /usage shows). The endpoint is not
//! documented, so any field may go away; everything here fails soft. The token is only ever sent to
//! api.anthropic.com. MacDock never refreshes it (that would rotate the refresh token under Claude Code):
//! when it has expired we wait until Claude Code runs and renews it.

use std::ffi::c_void;
use std::path::Path;

use serde_json::Value;
use windows::core::{w, PCWSTR};
use windows::Win32::Networking::WinHttp::*;

pub struct Window {
    pub label: &'static str,
    pub window_min: i64,
    pub used: f64,
    pub resets_at: i64,
}

/// Read the token and ask for the usage. Err carries a short reason for the flyout.
pub fn fetch(home: &Path, now: i64) -> Result<Vec<Window>, String> {
    let creds = std::fs::read_to_string(home.join(".claude").join(".credentials.json")).map_err(|_| crate::i18n::t("no Claude Code login").to_string())?;
    let v: Value = serde_json::from_str(&creds).map_err(|_| crate::i18n::t("unreadable credentials").to_string())?;
    let o = &v["claudeAiOauth"];
    let token = o["accessToken"].as_str().ok_or(crate::i18n::t("no OAuth token (API key login?)"))?;
    if o["expiresAt"].as_i64().is_some_and(|ms| ms / 1000 <= now) {
        return Err(crate::i18n::t("login expired; open Claude Code to renew it").into());
    }
    let (status, body) = get("api.anthropic.com", "/api/oauth/usage", &format!("Authorization: Bearer {token}\r\nanthropic-beta: oauth-2025-04-20\r\nAccept: application/json"))?;
    if status == 401 || status == 403 {
        return Err(crate::i18n::t("login rejected; open Claude Code to renew it").into());
    }
    if status == 429 {
        return Err(crate::i18n::t("rate limited, retrying later").into());
    }
    if status != 200 {
        return Err(crate::i18n::fmt!("usage endpoint answered {status}", "用量服务返回状态码 {status}"));
    }
    parse(&body)
}

pub fn parse(body: &str) -> Result<Vec<Window>, String> {
    let v: Value = serde_json::from_str(body).map_err(|_| crate::i18n::t("unexpected answer").to_string())?;
    let mut out = Vec::new();
    for (key, label, min) in [
        ("five_hour", "5-hour", 300),
        ("seven_day", "Weekly", 10080),
        ("seven_day_opus", "Weekly Opus", 10080),
        ("seven_day_sonnet", "Weekly Sonnet", 10080),
    ] {
        let w = &v[key];
        if let Some(used) = w["utilization"].as_f64() {
            let resets_at = w["resets_at"].as_str().and_then(crate::ai_usage::parse_iso).unwrap_or(0);
            out.push(Window { label, window_min: min, used, resets_at });
        }
    }
    if out.is_empty() {
        return Err(crate::i18n::t("no limits in the answer").into());
    }
    Ok(out)
}

struct H(*mut c_void);
impl Drop for H {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = WinHttpCloseHandle(self.0);
            }
        }
    }
}

/// HTTPS GET with WinHTTP (system proxy settings, 10 s timeouts). Returns (status, body).
pub(crate) fn get(host: &str, path: &str, headers: &str) -> Result<(u32, String), String> {
    let (status, body) = get_bytes(host, path, headers, 1 << 20)?;
    Ok((status, String::from_utf8_lossy(&body).into_owned()))
}

/// HTTPS POST with a request body. Returns (status, body).
pub(crate) fn post(host: &str, path: &str, headers: &str, body: &[u8]) -> Result<(u32, String), String> {
    let (status, body) = send("POST", host, path, headers, Some(body), 1 << 20)?;
    Ok((status, String::from_utf8_lossy(&body).into_owned()))
}

/// The same GET, the body as bytes and at most `limit` of them. Redirects (a GitHub release asset goes on to
/// its CDN host) are followed by WinHTTP.
pub(crate) fn get_bytes(host: &str, path: &str, headers: &str, limit: usize) -> Result<(u32, Vec<u8>), String> {
    send("GET", host, path, headers, None, limit)
}

fn send(method: &str, host: &str, path: &str, headers: &str, body: Option<&[u8]>, limit: usize) -> Result<(u32, Vec<u8>), String> {
    let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    let (verb_w, host_w, path_w) = (wide(method), wide(host), wide(path));
    let hdr: Vec<u16> = headers.encode_utf16().collect();
    unsafe {
        let s = H(WinHttpOpen(w!("MacDock"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0));
        if s.0.is_null() {
            return Err(crate::i18n::t("network unavailable").into());
        }
        let _ = WinHttpSetTimeouts(s.0, 10_000, 10_000, 10_000, 10_000);
        let c = H(WinHttpConnect(s.0, PCWSTR(host_w.as_ptr()), 443, 0));
        if c.0.is_null() {
            return Err(crate::i18n::fmt!("can't reach {host}", "无法连接 {host}"));
        }
        let r = H(WinHttpOpenRequest(c.0, PCWSTR(verb_w.as_ptr()), PCWSTR(path_w.as_ptr()), PCWSTR::null(), PCWSTR::null(), std::ptr::null(), WINHTTP_FLAG_SECURE));
        if r.0.is_null() {
            return Err(crate::i18n::t("request failed").into());
        }
        let (ptr, len) = match body {
            Some(b) => (Some(b.as_ptr() as *const c_void), b.len() as u32),
            None => (None, 0),
        };
        WinHttpSendRequest(r.0, Some(&hdr), ptr, len, len, 0).map_err(|_| crate::i18n::t("offline").to_string())?;
        WinHttpReceiveResponse(r.0, std::ptr::null_mut()).map_err(|_| crate::i18n::t("no answer").to_string())?;
        let mut status = 0u32;
        let mut len = 4u32;
        WinHttpQueryHeaders(r.0, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, PCWSTR::null(), Some(&mut status as *mut u32 as *mut c_void), &mut len, std::ptr::null_mut())
            .map_err(|_| crate::i18n::t("bad answer").to_string())?;
        let mut body = Vec::new();
        let mut buf = [0u8; 8192];
        loop {
            let mut n = 0u32;
            if WinHttpReadData(r.0, buf.as_mut_ptr() as *mut c_void, buf.len() as u32, &mut n).is_err() {
                return Err(crate::i18n::t("the download broke off").into()); // a partial body is not the answer
            }
            if n == 0 {
                break;
            }
            body.extend_from_slice(&buf[..n as usize]);
            if body.len() > limit {
                return Err(crate::i18n::t("answer too large").into());
            }
        }
        Ok((status, body))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_usage() {
        let b = r#"{"five_hour":{"utilization":7.0,"resets_at":"2026-11-03T18:09:59.970040+00:00"},
                    "seven_day":{"utilization":65.0,"resets_at":"2026-11-07T05:59:59.970059+00:00"},
                    "seven_day_opus":null}"#;
        let w = parse(b).unwrap();
        assert_eq!(w.len(), 2);
        assert_eq!((w[0].label, w[0].used), ("5-hour", 7.0));
        assert_eq!(w[1].resets_at, crate::ai_usage::parse_iso("2026-11-07T05:59:59Z").unwrap());
    }

    #[test]
    #[ignore] // live call with Jay's login: cargo test --release oauth_live -- --ignored --nocapture
    fn oauth_live() {
        let home = std::path::PathBuf::from(std::env::var("USERPROFILE").unwrap());
        match fetch(&home, crate::ai_usage::now()) {
            Ok(ws) => ws.iter().for_each(|w| println!("{} {}% resets {}", w.label, w.used, w.resets_at)),
            Err(e) => panic!("{e}"),
        }
    }
}
