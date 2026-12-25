//! Trae CN enterprise seat quota (`TraeUsage` in config.json).
//!
//! Trae stores its login token AES-128-CBC-encrypted in `%APPDATA%\Trae CN\User\globalStorage\storage.json`
//! under `iCubeAuthInfo://icube.cloudide` (Electron `safeStorage` custom scheme: 6-byte header, 32-byte random
//! salt, ciphertext; key and IV come from SHA-512 of the salt and a fixed 64-byte XOR mask). Decrypting it locally
//! avoids reading locked browser cookie databases. The JWT goes only in `X-Cloudide-Token` to `*.trae.cn` hosts,
//! and is never refreshed by MacDock: an expired token asks the user to sign in to Trae again.

use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::Value;
use tiny_skia::Pixmap;

use crate::ai_usage::{now, compact};
use crate::i18n;

const AUTH_KEY: &str = "iCubeAuthInfo://icube.cloudide";
const DEFAULT_HOST: &str = "console.enterprise.trae.cn";
const POLL_SECS: i64 = 120;
const BCRYPT_BLOCK_PADDING: u32 = 1;
/// v1e ^ w1e from Trae's key derivation (AES v1, header tc 05 10 00 00).
const MASK: [u8; 64] = [
    0x4d, 0xd4, 0xc2, 0xe6, 0xb8, 0x31, 0x62, 0x09, 0x0e, 0x52, 0xb3, 0xc7, 0xa6, 0x73, 0x3b, 0xa4,
    0x1c, 0xb2, 0x46, 0x2b, 0x82, 0x9a, 0xb5, 0x8a, 0x19, 0x6b, 0x39, 0xdb, 0x57, 0x17, 0x75, 0x24,
    0xf4, 0x9b, 0xaf, 0x7f, 0x08, 0xe8, 0xd6, 0x8d, 0x26, 0xa7, 0x2e, 0x37, 0xc1, 0xa9, 0x5a, 0x2f,
    0x1f, 0x05, 0xa5, 0x18, 0x92, 0xae, 0xf2, 0x94, 0x97, 0x32, 0xb6, 0x2a, 0x38, 0xaa, 0xdd, 0x58,
];

#[link(name = "bcrypt")]
extern "system" {
    fn BCryptOpenAlgorithmProvider(phAlgorithm: *mut *mut c_void, pszAlgId: *const u16, pszImplementation: *const u16, dwFlags: u32) -> i32;
    fn BCryptCloseAlgorithmProvider(hAlgorithm: *mut c_void, dwFlags: u32) -> i32;
    fn BCryptSetProperty(hObject: *mut c_void, pszProperty: *const u16, pbInput: *const u8, cbInput: u32, dwFlags: u32) -> i32;
    fn BCryptGetProperty(hObject: *mut c_void, pszProperty: *const u16, pbOutput: *mut u8, cbOutput: u32, pcbResult: *mut u32, dwFlags: u32) -> i32;
    fn BCryptGenerateSymmetricKey(hAlgorithm: *mut c_void, phKey: *mut *mut c_void, pbKeyObject: *mut u8, cbKeyObject: u32, pbSecret: *const u8, cbSecret: u32, dwFlags: u32) -> i32;
    fn BCryptDestroyKey(hKey: *mut c_void) -> i32;
    fn BCryptEncrypt(hKey: *mut c_void, pbInput: *const u8, cbInput: u32, pPaddingInfo: *const c_void, pbIV: *mut u8, cbIV: u32, pbOutput: *mut u8, cbOutput: u32, pcbResult: *mut u32, dwFlags: u32) -> i32;
    fn BCryptDecrypt(hKey: *mut c_void, pbInput: *const u8, cbInput: u32, pPaddingInfo: *const c_void, pbIV: *mut u8, cbIV: u32, pbOutput: *mut u8, cbOutput: u32, pcbResult: *mut u32, dwFlags: u32) -> i32;
    fn BCryptHash(hAlgorithm: *mut c_void, pbSecret: *const u8, cbSecret: u32, pbInput: *const u8, cbInput: u32, pbOutput: *mut u8, cbOutput: u32) -> i32;
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

struct Alg(*mut c_void);
impl Drop for Alg {
    fn drop(&mut self) {
        unsafe { BCryptCloseAlgorithmProvider(self.0, 0); }
    }
}
struct Key(*mut c_void);
impl Drop for Key {
    fn drop(&mut self) {
        unsafe { BCryptDestroyKey(self.0); }
    }
}

fn sha512(data: &[u8]) -> Option<[u8; 64]> {
    unsafe {
        let mut h = std::ptr::null_mut();
        if BCryptOpenAlgorithmProvider(&mut h, wide("SHA512").as_ptr(), std::ptr::null(), 0) != 0 {
            return None;
        }
        let alg = Alg(h);
        let mut out = [0u8; 64];
        (BCryptHash(alg.0, std::ptr::null(), 0, data.as_ptr(), data.len() as u32, out.as_mut_ptr(), out.len() as u32) == 0).then_some(out)
    }
}

fn aes_cbc(encrypt: bool, key: &[u8], iv: &[u8], input: &[u8]) -> Option<Vec<u8>> {
    if iv.len() != 16 || key.len() != 16 || input.is_empty() {
        return None;
    }
    unsafe {
        let mut h = std::ptr::null_mut();
        if BCryptOpenAlgorithmProvider(&mut h, wide("AES").as_ptr(), std::ptr::null(), 0) != 0 {
            return None;
        }
        let alg = Alg(h);
        let mode = wide("ChainingModeCBC");
        if BCryptSetProperty(alg.0, wide("ChainingMode").as_ptr(), mode.as_ptr() as *const u8, (mode.len() * 2) as u32, 0) != 0 {
            return None;
        }
        let mut obj_len = 0u32;
        let mut got = 0u32;
        if BCryptGetProperty(alg.0, wide("ObjectLength").as_ptr(), &mut obj_len as *mut u32 as *mut u8, 4, &mut got, 0) != 0 || obj_len == 0 {
            return None;
        }
        let mut obj = vec![0u8; obj_len as usize];
        let mut kh = std::ptr::null_mut();
        if BCryptGenerateSymmetricKey(alg.0, &mut kh, obj.as_mut_ptr(), obj.len() as u32, key.as_ptr(), key.len() as u32, 0) != 0 {
            return None;
        }
        let key_handle = Key(kh);
        // CNG overwrites the IV with the last ciphertext block: always pass a copy
        let mut iv_copy = iv.to_vec();
        let cap = if encrypt { input.len() + 32 } else { input.len() };
        let mut out = vec![0u8; cap];
        let mut written = 0u32;
        let st = if encrypt {
            BCryptEncrypt(key_handle.0, input.as_ptr(), input.len() as u32, std::ptr::null(), iv_copy.as_mut_ptr(), 16, out.as_mut_ptr(), out.len() as u32, &mut written, BCRYPT_BLOCK_PADDING)
        } else {
            BCryptDecrypt(key_handle.0, input.as_ptr(), input.len() as u32, std::ptr::null(), iv_copy.as_mut_ptr(), 16, out.as_mut_ptr(), out.len() as u32, &mut written, BCRYPT_BLOCK_PADDING)
        };
        if st != 0 {
            return None;
        }
        out.truncate(written as usize);
        Some(out)
    }
}

// ------------------------------------------------------------------ base64 & JWT

fn b64(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for &b in s.as_bytes() {
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' => break,
            b' ' | b'\r' | b'\n' | b'\t' => continue,
            _ => return None,
        };
        acc = (acc << 6) | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}

fn jwt_exp(token: &str) -> Option<i64> {
    let seg = token.split('.').nth(1)?;
    let v: Value = serde_json::from_slice(&b64(seg)?).ok()?;
    v["exp"].as_i64()
}

// ------------------------------------------------------------------ local token

pub fn storage_path() -> Option<PathBuf> {
    let appdata = PathBuf::from(std::env::var_os("APPDATA")?);
    for dir in ["Trae CN", "Trae"] {
        let p = appdata.join(dir).join("User").join("globalStorage").join("storage.json");
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

/// Trae is installed / has a profile on this machine.
pub fn installed() -> bool {
    storage_path().is_some()
}

fn decrypt_storage(raw: &[u8]) -> Result<(String, i64, String, String), String> {
    if raw.len() < 38 + 16 || raw[0..6] != [0x74, 0x63, 0x05, 0x10, 0x00, 0x00] {
        return Err(i18n::t("unreadable credentials").into());
    }
    let r = &raw[6..38];
    let mut n = Vec::with_capacity(128);
    n.extend_from_slice(&sha512(r).ok_or_else(|| i18n::t("request failed").to_string())?);
    n.extend_from_slice(&MASK);
    let c = sha512(&n).ok_or_else(|| i18n::t("request failed").to_string())?;
    let plain = aes_cbc(false, &c[0..16], &c[16..32], &raw[38..]).ok_or_else(|| i18n::t("unreadable credentials").to_string())?;
    if plain.len() < 64 {
        return Err(i18n::t("unreadable credentials").into());
    }
    let body = &plain[64..];
    if sha512(body).map(|h| h.to_vec()) != Some(plain[..64].to_vec()) {
        return Err(i18n::t("unreadable credentials").into());
    }
    parse_user_info(std::str::from_utf8(body).map_err(|_| i18n::t("unreadable credentials").to_string())?)
}

fn parse_user_info(json: &str) -> Result<(String, i64, String, String), String> {
    let v: Value = serde_json::from_str(json).map_err(|_| i18n::t("unreadable credentials").to_string())?;
    let u = if v.get("token").is_some() { &v } else { &v["userInfo"] };
    let token = u["token"].as_str().filter(|t| t.split('.').count() >= 2).ok_or_else(|| i18n::t("no Trae login token in storage").to_string())?;
    let exp = jwt_exp(token).unwrap_or(0);
    let api_host = u["account"]["saasBootConfig"]["apiHost"].as_str().or_else(|| u["saasBootConfig"]["apiHost"].as_str());
    let host = safe_host(api_host);
    let scope = u["account"]["scope"].as_str().unwrap_or("").to_string();
    Ok((token.to_string(), exp, host, scope))
}

/// Only ever send the token to a .trae.cn host over HTTPS (an apiHost string in storage is config data).
fn safe_host(api_host: Option<&str>) -> String {
    let Some(raw) = api_host.map(str::trim).filter(|s| !s.is_empty()) else { return DEFAULT_HOST.into() };
    let no_scheme = raw.strip_prefix("https://").or_else(|| raw.strip_prefix("http://")).unwrap_or(raw);
    let host: String = no_scheme.chars().take_while(|c| *c != '/' && *c != ':').collect::<String>().to_ascii_lowercase();
    if host == "trae.cn" || host.ends_with(".trae.cn") {
        host
    } else {
        DEFAULT_HOST.into()
    }
}

fn login_expired_msg() -> String {
    i18n::t("login expired; open Trae to renew it").into()
}

fn read_login(path: &Path) -> Result<(String, i64, String, String), String> {
    let text = std::fs::read_to_string(path).map_err(|_| i18n::fmt!("can't read {}", "无法读取 {}", path.display()))?;
    let v: Value = serde_json::from_str(&text).map_err(|_| i18n::t("unreadable credentials").to_string())?;
    let b64s = v[AUTH_KEY].as_str().ok_or_else(|| i18n::t("no Trae login token in storage").to_string())?;
    let raw = b64(b64s).ok_or_else(|| i18n::t("unreadable credentials").to_string())?;
    decrypt_storage(&raw)
}

// ------------------------------------------------------------------ API parsing

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ModelUse {
    pub name: String,
    pub cost: f64,
    pub tokens: u64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshot {
    pub has_data: bool,
    pub used: f64,
    pub quota: f64,
    pub models: Vec<ModelUse>,
    pub start_date: String,
    pub end_date: String,
    /// unix seconds when the quota resets
    pub reset_at: i64,
    pub updated: i64,
    pub scope: String,
    pub note: Option<String>,
}

impl Snapshot {
    pub fn pct(&self) -> f64 {
        if self.quota > 0.0 { self.used * 100.0 / self.quota } else { 0.0 }
    }

    /// Short menu bar text next to the Trae logo.
    pub fn bar_label(&self) -> String {
        if self.has_data {
            format!("{:.0}%", self.pct())
        } else {
            "…".into()
        }
    }
}

fn check_code(v: &Value) -> Result<(), String> {
    if let Some(code) = v["code"].as_i64().filter(|c| *c != 0) {
        let msg = v["message"].as_str().or_else(|| v["msg"].as_str()).unwrap_or("");
        return Err(if msg.is_empty() { format!("code {code}") } else { format!("{msg} ({code})") });
    }
    Ok(())
}

fn field<'a>(v: &'a Value, key: &str) -> &'a Value {
    if v.get(key).is_some() { &v[key] } else { &v["data"][key] }
}

fn parse_quota(body: &str) -> Result<f64, String> {
    let v: Value = serde_json::from_str(body).map_err(|_| i18n::t("unexpected answer").to_string())?;
    check_code(&v)?;
    field(&v, "user_model_quota")["seat_pool_currency_quota"]
        .as_f64()
        .ok_or_else(|| i18n::t("no limits in the answer").to_string())
}

fn parse_models(body: &str) -> Result<(f64, Vec<ModelUse>), String> {
    let v: Value = serde_json::from_str(body).map_err(|_| i18n::t("unexpected answer").to_string())?;
    check_code(&v)?;
    let list = field(&v, "user_usage_list").as_array().ok_or_else(|| i18n::t("unexpected answer").to_string())?;
    let mut used = 0.0;
    let mut models: Vec<ModelUse> = Vec::new();
    for item in list {
        let Some(details) = item["in_seat_detail"]["chat_usage_details"].as_array() else { continue };
        for d in details {
            let cost = d["total_cost_currency"].as_f64().unwrap_or(0.0);
            let tok = d["total_token_usage"].as_u64().unwrap_or(0);
            let name = d["display_name"].as_str().filter(|s| !s.trim().is_empty())
                .or_else(|| d["config_name"].as_str().filter(|s| !s.trim().is_empty()))
                .unwrap_or("Model");
            used += cost;
            if let Some(m) = models.iter_mut().find(|m| m.name == name) {
                m.cost += cost;
                m.tokens += tok;
            } else {
                models.push(ModelUse { name: name.to_string(), cost, tokens: tok });
            }
        }
    }
    models.retain(|m| m.cost > 0.0 || m.tokens > 0);
    models.sort_by(|a, b| b.cost.total_cmp(&a.cost));
    Ok((used, models))
}

/// (start date, end date, reset unix seconds) from core data's millisecond timestamps.
fn parse_cycle(body: &str, utc_off: i64) -> Option<(String, String, i64)> {
    let v: Value = serde_json::from_str(body).ok()?;
    check_code(&v).ok()?;
    let d = if v.get("Data").is_some() { &v["Data"] } else { &v["data"] };
    let start = d["ChatStartTime"].as_i64()? / 1000;
    let end = d["ChatEndTime"].as_i64()? / 1000;
    let reset = d["ResetTime"].as_i64().map(|r| r / 1000).unwrap_or(end);
    Some((ymd(start + utc_off), ymd(end + utc_off), reset))
}

fn ymd(ts: i64) -> String {
    let z = ts.div_euclid(86400) + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = (z - era * 146097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}")
}

fn utc_offset() -> i64 {
    use windows::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};
    let mut tz = TIME_ZONE_INFORMATION::default();
    let r = unsafe { GetTimeZoneInformation(&mut tz) };
    let bias = tz.Bias + if r == 2 { tz.DaylightBias } else { tz.StandardBias };
    -(bias as i64) * 60
}

fn post_json(host: &str, path: &str, token: &str) -> Result<String, String> {
    if host != "trae.cn" && !host.ends_with(".trae.cn") {
        return Err(i18n::t("unexpected answer").into());
    }
    let headers = format!("Content-Type: application/json\r\nX-Cloudide-Token: {token}\r\nAccept: application/json\r\n");
    let (status, body) = crate::claude_oauth::post(host, path, &headers, b"{}")?;
    if status == 401 || status == 403 {
        return Err(login_expired_msg());
    }
    if status == 429 {
        return Err(i18n::t("rate limited, retrying later").into());
    }
    if status != 200 {
        return Err(i18n::fmt!("usage endpoint answered {status}", "用量服务返回状态码 {status}"));
    }
    Ok(body)
}

// ------------------------------------------------------------------ worker

static SUMMARY: Mutex<Option<Arc<Snapshot>>> = Mutex::new(None);
static GEN: AtomicU64 = AtomicU64::new(0);
static ENABLED: AtomicBool = AtomicBool::new(true);
static FORCE: AtomicBool = AtomicBool::new(false);
static PAUSED: AtomicBool = AtomicBool::new(false);
static FETCHING: AtomicBool = AtomicBool::new(false);
static STARTED: OnceLock<()> = OnceLock::new();
static EXE: OnceLock<String> = OnceLock::new();
static LOGO: OnceLock<Arc<Pixmap>> = OnceLock::new();

pub fn summary() -> Option<Arc<Snapshot>> {
    SUMMARY.lock().ok()?.clone()
}

#[cfg(test)]
pub fn set_test_snapshot(s: Snapshot) {
    *SUMMARY.lock().unwrap() = Some(Arc::new(s));
    GEN.fetch_add(1, Ordering::Relaxed);
}

pub fn generation() -> u64 {
    GEN.load(Ordering::Relaxed)
}

pub fn fetching() -> bool {
    FETCHING.load(Ordering::Relaxed)
}

pub fn set_enabled(on: bool) {
    ENABLED.store(on, Ordering::Relaxed);
    if on {
        FORCE.store(true, Ordering::Relaxed);
    }
}

pub fn set_paused(on: bool) {
    PAUSED.store(on, Ordering::Relaxed);
}

/// Ask the worker to fetch again on its next wake (within a second).
pub fn refresh_now() {
    FORCE.store(true, Ordering::Relaxed);
    GEN.fetch_add(1, Ordering::Relaxed);
}

pub fn exe_path() -> String {
    EXE.get().cloned().unwrap_or_default()
}

/// The Trae logo as premultiplied BGRA. Uses SHDefExtractIconW directly (synchronous GDI, no Shell COM),
/// because the menu bar's first frame draws before the STA message loop can pump IShellItemImageFactory calls.
/// Only a successful load is cached so an early miss can retry on the next frame.
pub fn logo() -> Option<Arc<Pixmap>> {
    if let Some(l) = LOGO.get() {
        return Some(l.clone());
    }
    let path = exe_path();
    if path.is_empty() {
        return None;
    }
    use windows::Win32::UI::Shell::SHDefExtractIconW;
    use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, HICON};
    let wpath = wide(&path);
    let mut hicon = HICON::default();
    let found = unsafe {
        let res = SHDefExtractIconW(windows::core::PCWSTR(wpath.as_ptr()), 0, 0, Some(&mut hicon), None, 64);
        if res.is_ok() && !hicon.0.is_null() {
            let pm = crate::gfx::icon_pixmap(hicon, 64).map(Arc::new);
            let _ = DestroyIcon(hicon);
            pm
        } else {
            None
        }
    };
    if let Some(pm) = found.clone() {
        let _ = LOGO.set(pm);
    }
    found
}

/// Find the Trae executable for its logo and "Open Trae": pinned dock entries, running windows, default install dirs.
fn find_exe(pinned: &[String]) -> String {
    let want = |p: &str| {
        let name = Path::new(p).file_name().map(|s| s.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
        (name == "trae cn.exe" || name == "trae.exe") && Path::new(p).is_file()
    };
    for p in pinned {
        if want(p) {
            return p.clone();
        }
        if p.to_ascii_lowercase().ends_with(".lnk") {
            if let Some(t) = crate::shell::link_target(p).filter(|t| want(t)) {
                return t;
            }
        }
    }
    if let Some(p) = running_trae_exe() {
        return p;
    }
    if let Some(la) = std::env::var_os("LOCALAPPDATA") {
        for rel in ["Programs\\Trae CN\\Trae CN.exe", "Programs\\Trae\\Trae.exe"] {
            let p = PathBuf::from(&la).join(rel);
            if p.is_file() {
                return p.to_string_lossy().into_owned();
            }
        }
    }
    String::new()
}

fn running_trae_exe() -> Option<String> {
    use windows::core::PWSTR;
    use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM};
    use windows::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION};
    use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowThreadProcessId, IsWindowVisible};

    unsafe extern "system" fn cb(h: HWND, l: LPARAM) -> windows::Win32::Foundation::BOOL {
        if !IsWindowVisible(h).as_bool() {
            return true.into();
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, Some(&mut pid));
        let hproc = match OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
            Ok(p) => p,
            Err(_) => return true.into(),
        };
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(hproc, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
        let _ = CloseHandle(hproc);
        if ok {
            let path = String::from_utf16_lossy(&buf[..len as usize]);
            let low = path.to_ascii_lowercase();
            if low.ends_with("\\trae cn.exe") || low.ends_with("\\trae.exe") {
                *(l.0 as *mut String) = path;
                return false.into();
            }
        }
        true.into()
    }
    let mut out = String::new();
    unsafe { let _ = EnumWindows(Some(cb), LPARAM(&mut out as *mut String as isize)); };
    (!out.is_empty()).then_some(out)
}

pub fn start(pinned: Vec<String>) {
    if STARTED.set(()).is_err() {
        return;
    }
    let _ = EXE.set(find_exe(&pinned));
    std::thread::Builder::new()
        .name("trae-usage".into())
        .spawn(move || {
            let mut cached: Option<(PathBuf, SystemTime, String, i64, String, String)> = None; // path, mtime, token, exp, host, scope
            let mut next_fetch = 0i64;
            let mut last: Option<Snapshot> = None;
            loop {
                if !ENABLED.load(Ordering::Relaxed) || PAUSED.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_secs(2));
                    continue;
                }
                let force = FORCE.swap(false, Ordering::Relaxed);
                let now_s = now();
                let path = storage_path();
                let mtime = path.as_ref().and_then(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok());
                let stale_cache = match (&cached, &path, &mtime) {
                    (Some((cp, cm, ..)), Some(p), Some(m)) => cp != p || cm != m,
                    (None, Some(_), _) => true,
                    _ => false,
                };
                if stale_cache {
                    let p = path.clone().unwrap();
                    match read_login(&p) {
                        Ok((tok, exp, host, scope)) => {
                            cached = Some((p, mtime.unwrap_or(UNIX_EPOCH), tok, exp, host, scope));
                            next_fetch = 0; // storage changed (e.g. fresh login): re-read immediately
                        }
                        Err(e) => {
                            cached = None;
                            let mut snap = last.clone().unwrap_or_default();
                            snap.note = Some(e);
                            publish(&mut last, snap);
                            next_fetch = now_s + 10;
                        }
                    }
                }
                if now_s >= next_fetch || force {
                    let mut out = last.clone().unwrap_or_default();
                    match &cached {
                        None => {
                            out.note = Some(i18n::t("no Trae login token in storage").into());
                        }
                        Some((_, _, tok, exp, host, scope)) => {
                            if *exp > 0 && *exp <= now_s + 30 {
                                out.note = Some(login_expired_msg());
                            } else {
                                FETCHING.store(true, Ordering::Relaxed);
                                GEN.fetch_add(1, Ordering::Relaxed);
                                fetch_seat(tok, host, scope, &mut out);
                                FETCHING.store(false, Ordering::Relaxed);
                            }
                        }
                    }
                    next_fetch = now_s + if out.has_data && out.note.is_none() { POLL_SECS } else { 60 };
                    if cached.is_none() && path.is_some() {
                        // token unreadable / expired: check storage again in 10 s without spamming POSTs
                        next_fetch = now_s + 10;
                    }
                    publish(&mut last, out);
                }
                std::thread::sleep(Duration::from_secs(2));
            }
        })
        .ok();
}

fn publish(last: &mut Option<Snapshot>, snap: Snapshot) {
    let changed = last.as_ref() != Some(&snap);
    *last = Some(snap.clone());
    *SUMMARY.lock().unwrap() = Some(Arc::new(snap));
    if changed {
        GEN.fetch_add(1, Ordering::Relaxed);
    }
}

fn fetch_seat(token: &str, host: &str, scope: &str, out: &mut Snapshot) {
    let base = "/trae/gtm/tob/api/v1/config";
    let q = post_json(host, &format!("{base}/get_personal_quota"), token).and_then(|b| parse_quota(&b));
    let u = post_json(host, &format!("{base}/get_user_model_usage"), token).and_then(|b| parse_models(&b));
    match (q, u) {
        (Ok(quota), Ok((used, models))) => {
            out.quota = quota;
            out.used = used;
            out.models = models;
            out.has_data = true;
            out.scope = scope.to_string();
            out.updated = now();
            out.note = None;
        }
        (Err(e), _) | (_, Err(e)) => {
            out.note = Some(e);
        }
    }
    // cycle dates are best-effort: a hiccup here keeps the last known period
    if let Ok(b) = post_json(host, &format!("{base}/get_personal_core_data"), token) {
        if let Some((sd, ed, reset)) = parse_cycle(&b, utc_offset()) {
            out.start_date = sd;
            out.end_date = ed;
            out.reset_at = reset;
        }
    }
}

// ------------------------------------------------------------------ formatting helpers used by the UI

pub fn money(v: f64) -> String {
    if v.abs() >= 1000.0 { format!("{v:.2}") } else { format!("{v:.3}") }
}

pub fn tokens_short(n: u64) -> String {
    compact(n as f64)
}

pub fn time_hm(ts: i64) -> String {
    let t = ts + utc_offset();
    let s = t.rem_euclid(86400);
    format!("{:02}:{:02}", s / 3600, (s % 3600) / 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_jwt(exp: i64) -> String {
        // base64url without padding
        let b64url = |b: &[u8]| -> String {
            const A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
            let mut s = String::new();
            for chunk in b.chunks(3) {
                let n = (chunk[0] as u32) << 16 | (chunk.get(1).copied().unwrap_or(0) as u32) << 8 | chunk.get(2).copied().unwrap_or(0) as u32;
                s.push(A[(n >> 18) as usize & 63] as char);
                s.push(A[(n >> 12) as usize & 63] as char);
                if chunk.len() > 1 { s.push(A[(n >> 6) as usize & 63] as char); }
                if chunk.len() > 2 { s.push(A[n as usize & 63] as char); }
            }
            s
        };
        let header = b64url(br#"{"alg":"HS256","typ":"JWT"}"#);
        let payload = format!("{{\"exp\":{exp}}}");
        format!("{header}.{}.sig", b64url(payload.as_bytes()))
    }

    fn encrypt_blob(user_info_json: &str) -> Vec<u8> {
        let r = [0x5Au8; 32];
        let mut n = Vec::new();
        n.extend_from_slice(&sha512(&r).unwrap());
        n.extend_from_slice(&MASK);
        let c = sha512(&n).unwrap();
        let body = user_info_json.as_bytes();
        let mut plain = sha512(body).unwrap().to_vec();
        plain.extend_from_slice(body);
        let mut raw = vec![0x74, 0x63, 0x05, 0x10, 0x00, 0x00];
        raw.extend_from_slice(&r);
        raw.extend_from_slice(&aes_cbc(true, &c[0..16], &c[16..32], &plain).unwrap());
        raw
    }

    #[test]
    fn decrypts_trae_storage_roundtrip() {
        let exp = now() + 3600;
        let tok = make_jwt(exp);
        let json = format!("{{\"token\":\"{tok}\",\"account\":{{\"scope\":\"saas\",\"saasBootConfig\":{{\"apiHost\":\"https://console.enterprise.trae.cn/api\"}}}}}}");
        let raw = encrypt_blob(&json);
        let (got_tok, got_exp, host, scope) = decrypt_storage(&raw).unwrap();
        assert_eq!(got_tok, tok);
        assert_eq!(got_exp, exp);
        assert_eq!(host, "console.enterprise.trae.cn");
        assert_eq!(scope, "saas");

        // corrupted header and tampered hash are rejected
        let mut bad = raw.clone();
        bad[0] = 0;
        assert!(decrypt_storage(&bad).is_err());
        let mut bad2 = raw;
        let last = bad2.len() - 1;
        bad2[last] ^= 1;
        assert!(decrypt_storage(&bad2).is_err());
    }

    #[test]
    fn safe_host_never_leaves_trae_cn() {
        assert_eq!(safe_host(Some("https://api.trae.cn/v1")), "api.trae.cn");
        assert_eq!(safe_host(Some("console.enterprise.trae.cn:443/x")), "console.enterprise.trae.cn");
        assert_eq!(safe_host(Some("https://evil.trae.cn.attacker.com/")), DEFAULT_HOST);
        assert_eq!(safe_host(Some("https://example.com")), DEFAULT_HOST);
        assert_eq!(safe_host(None), DEFAULT_HOST);
    }

    #[test]
    fn parses_enterprise_usage_payloads() {
        let q = parse_quota(r#"{"code":0,"user_model_quota":{"seat_pool_currency_quota":500,"paygo_currency_quota":9999999999}}"#).unwrap();
        assert!((q - 500.0).abs() < 1e-6);
        assert!(parse_quota(r#"{"code":40101,"message":"unauthorized"}"#).is_err());

        let u = parse_models(r#"{
            "code": 0,
            "user_usage_list": [{
                "in_seat_detail": {
                    "cue_token_usage": 12,
                    "chat_usage_details": [
                        {"config_name":"m1","display_name":"Model-A","total_cost_currency":12.5,"total_token_usage":1200000},
                        {"config_name":"m1","display_name":"Model-A","total_cost_currency":0.25,"total_token_usage":100},
                        {"config_name":"m2","display_name":"Model-B","total_cost_currency":20.0,"total_token_usage":500000}
                    ]
                }
            }]
        }"#).unwrap();
        assert!((u.0 - 32.75).abs() < 1e-6);
        assert_eq!(u.1.len(), 2);
        assert_eq!(u.1[0].name, "Model-B");
        assert!((u.1[0].cost - 20.0).abs() < 1e-6);
        assert_eq!(u.1[0].tokens, 500_000);
        assert_eq!(u.1[1].name, "Model-A");
        assert!((u.1[1].cost - 12.75).abs() < 1e-6);
        assert_eq!(u.1[1].tokens, 1_200_100);

        // reset ms timestamps: 1767196800000 = 2026-01-01 00:00 +08:00, reset 1769875200000 = 2026-02-01
        let cyc = parse_cycle(r#"{"code":0,"Data":{"ChatStartTime":1767196800000,"ChatEndTime":1769875199000,"ResetTime":1769875200000}}"#, 8 * 3600).unwrap();
        assert_eq!(cyc.0, "2026-01-01");
        assert_eq!(cyc.1, "2026-01-31");
        assert_eq!(cyc.2, 1769875200);
        assert_eq!(ymd(1769875200 + 8 * 3600), "2026-02-01");
    }

    #[test]
    #[ignore] // reads real Trae exe icon: cargo test trae_logo_win32 -- --ignored --nocapture
    fn trae_logo_win32() {
        let _ = EXE.set(find_exe(&[]));
        let pm = logo().expect("logo from exe via SHDefExtractIconW");
        assert!(pm.width() == 64 && pm.height() == 64);
        let non_zero = pm.data().iter().filter(|&&b| b != 0).count();
        println!("logo non-zero bytes: {}", non_zero);
        assert!(non_zero > 1000);
    }

    #[test]
    #[ignore] // live Trae login + network + COM icon: cargo test --release trae_live -- --ignored --nocapture
    fn trae_live() {
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        }
        let exe = find_exe(&[]);
        println!("exe: {exe}");
        assert!(!exe.is_empty());
        let _ = EXE.set(exe.clone());
        let logo_pm = logo();
        println!("logo loaded: {}", logo_pm.is_some());
        assert!(logo_pm.is_some());
        let sp = storage_path().expect("storage.json");
        let (tok, exp, host, scope) = read_login(&sp).expect("decrypt storage");
        println!("token len {} exp {} host {} scope {}", tok.len(), exp, host, scope);
        assert!(exp > now());
        let mut snap = Snapshot::default();
        fetch_seat(&tok, &host, &scope, &mut snap);
        println!("has_data={} used={:.4} quota={} pct={:.2}% cycle={}..{} reset={} note={:?} models={}",
            snap.has_data, snap.used, snap.quota, snap.pct(), snap.start_date, snap.end_date, snap.reset_at, snap.note, snap.models.len());
        for m in snap.models.iter().take(6) {
            println!("  {} -> {:.3} ({} tok)", m.name, m.cost, m.tokens);
        }
        assert!(snap.has_data, "fetch failed: {:?}", snap.note);
        set_test_snapshot(snap);
        let mut fly = crate::fly_trae::TraeFly::new();
        crate::i18n::set("zh-CN");
        let (w, h, px) = crate::flyout::snapshot(&mut fly, 1.5);
        let dir = std::env::var("SNAP_DIR").unwrap_or_else(|_| std::env::temp_dir().to_string_lossy().into_owned());
        let out = format!("{dir}\\trae_live_card.png");
        assert!(crate::gfx::save_png(&out, w, h, &px));
        println!("saved {out}");

        // sample of the menu bar slot: 18 DIP logo + label on a dark strip and a bright strip (3x scale)
        if let Some(lg) = logo_pm {
            let mut pm = tiny_skia::Pixmap::new(240 * 3, 60 * 3).unwrap();
            let draw_row = |pm: &mut tiny_skia::Pixmap, y_off: i32, bg: (u8, u8, u8)| {
                for py in y_off..y_off + 30 * 3 {
                    for px in 0..240 * 3 {
                        let i = (py * 240 * 3 + px) as usize * 4;
                        pm.data_mut()[i..i + 4].copy_from_slice(&[bg.2, bg.1, bg.0, 255]);
                    }
                }
                let tf = tiny_skia::Transform::from_scale(54.0 / lg.width() as f32, 54.0 / lg.height() as f32).post_translate(36.0, (y_off + 18) as f32);
                pm.draw_pixmap(0, 0, (&*lg).as_ref(), &tiny_skia::PixmapPaint { quality: tiny_skia::FilterQuality::Bicubic, ..Default::default() }, tf, None);
            };
            draw_row(&mut pm, 0, (30, 30, 34));
            draw_row(&mut pm, 90, (238, 238, 240));
            crate::gfx::save_png(&format!("{dir}\\trae_bar_logo_sample.png"), pm.width(), pm.height(), pm.data());
            println!("saved bar logo sample");
        }
    }
}
