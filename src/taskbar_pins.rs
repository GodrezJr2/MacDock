//! The apps pinned to the Windows taskbar, in taskbar order, so a new dock starts with them (and Settings can add
//! them later).
//!
//! Explorer keeps the pins in HKCU\…\Explorer\Taskband, value Favorites: a 0x00 byte, then per pin a u32 length and
//! that many bytes of shell item ID list, each pin followed by 0x00 (another one follows) or 0xFF (the end). Store apps
//! are AppsFolder items there; everything else is a shortcut in …\Quick Launch\User Pinned\TaskBar, which is also
//! the fallback when the value is missing.

use windows::core::{w, Interface};
use windows::Win32::Storage::EnhancedStorage::PKEY_AppUserModel_ID;
use windows::Win32::System::Com::{CoInitializeEx, CoTaskMemFree, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_BINARY};
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, GPS_DEFAULT};
use windows::Win32::UI::Shell::{
    IShellItem, IShellItem2, SHCreateItemFromIDList, SIGDN, SIGDN_FILESYSPATH, SIGDN_PARENTRELATIVEPARSING,
};

use crate::shell::eq_ic;

const EXPLORER: &str = r"shell:AppsFolder\Microsoft.Windows.Explorer";

/// Dock entries (shell:AppsFolder\… or a .lnk path) for the taskbar's pinned apps, left to right, no duplicates.
pub fn pinned() -> Vec<String> {
    unsafe {
        // balanced: S_OK and S_FALSE both need the uninitialize; another apartment mode is used as it is
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let mut specs: Vec<String> = favorites().map(|blob| split_favorites(&blob).iter().filter_map(|p| spec_of(p)).collect()).unwrap_or_default();
        if specs.is_empty() {
            specs = folder_shortcuts();
        }
        if com.is_ok() {
            CoUninitialize();
        }
        let mut out: Vec<String> = Vec::new();
        for s in specs {
            if !out.iter().any(|o| eq_ic(o, &s)) {
                out.push(s);
            }
        }
        out
    }
}

fn favorites() -> Option<Vec<u8>> {
    let key = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Taskband");
    unsafe {
        let mut len = 0u32;
        RegGetValueW(HKEY_CURRENT_USER, key, w!("Favorites"), RRF_RT_REG_BINARY, None, None, Some(&mut len)).ok().ok()?;
        let mut buf = vec![0u8; len as usize];
        RegGetValueW(HKEY_CURRENT_USER, key, w!("Favorites"), RRF_RT_REG_BINARY, None, Some(buf.as_mut_ptr() as *mut _), Some(&mut len))
            .ok()
            .ok()?;
        buf.truncate(len as usize);
        Some(buf)
    }
}

/// The ID lists in a Favorites value, each one checked to end with its terminator inside its own bytes.
fn split_favorites(blob: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    let mut p = 0;
    while blob.get(p) == Some(&0) {
        let Some(len) = blob.get(p + 1..p + 5).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize) else { break };
        let Some(pidl) = blob.get(p + 5..p + 5 + len) else { break };
        if id_list_ok(pidl) {
            out.push(pidl);
        }
        p += 5 + len;
    }
    out
}

/// Item IDs (a u16 size each, size included) that stay inside `b` and end with a zero u16.
fn id_list_ok(b: &[u8]) -> bool {
    let mut q = 0;
    while let Some(s) = b.get(q..q + 2) {
        let cb = u16::from_le_bytes([s[0], s[1]]) as usize;
        if cb == 0 {
            return true;
        }
        if cb < 2 {
            return false;
        }
        q += cb;
    }
    false
}

unsafe fn name(item: &IShellItem, kind: SIGDN) -> Option<String> {
    let p = item.GetDisplayName(kind).ok()?;
    let s = p.to_string().ok();
    CoTaskMemFree(Some(p.0 as *const _));
    s.filter(|s| !s.is_empty())
}

/// One pin as a dock entry: a Store app by its AppUserModelID, a shortcut by its path.
unsafe fn spec_of(pidl: &[u8]) -> Option<String> {
    let owned = pidl.to_vec(); // the item may outlive the registry buffer's borrow
    let item: IShellItem = SHCreateItemFromIDList(owned.as_ptr() as *const ITEMIDLIST).ok()?;
    if let Some(path) = name(&item, SIGDN_FILESYSPATH) {
        return Some(shortcut_spec(path));
    }
    let aumid = item
        .cast::<IShellItem2>()
        .ok()
        .and_then(|i2| i2.GetPropertyStore::<IPropertyStore>(GPS_DEFAULT).ok())
        .and_then(|ps| crate::shell::read_string(&ps, &PKEY_AppUserModel_ID))
        .or_else(|| name(&item, SIGDN_PARENTRELATIVEPARSING))?;
    Some(format!("shell:AppsFolder\\{aumid}"))
}

/// The taskbar's File Explorer shortcut becomes the dock's usual Explorer entry; other shortcuts stay shortcuts, so
/// their arguments (a browser profile, a web app) launch as they do from the taskbar.
fn shortcut_spec(path: String) -> String {
    if path.to_lowercase().ends_with(".lnk") && crate::shell::shortcut_identity(&path).0.is_some_and(|a| eq_ic(&a, "Microsoft.Windows.Explorer")) {
        return EXPLORER.to_string();
    }
    path
}

fn folder_shortcuts() -> Vec<String> {
    let dir = format!("{}\\Microsoft\\Internet Explorer\\Quick Launch\\User Pinned\\TaskBar", std::env::var("APPDATA").unwrap_or_default());
    let mut v: Vec<String> = std::fs::read_dir(&dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path().to_string_lossy().into_owned())
        .filter(|p| p.to_lowercase().ends_with(".lnk"))
        .collect();
    v.sort_by_key(|p| p.to_lowercase());
    v.into_iter().map(shortcut_spec).collect()
}

/// `pins` as a new dock's pinned list: the Apps item goes right after File Explorer, like Launchpad after Finder.
pub fn with_apps_item(mut pins: Vec<String>) -> Vec<String> {
    let at = pins.iter().position(|p| eq_ic(p, EXPLORER)).map_or(0, |i| i + 1);
    pins.insert(at, crate::config::APPS_ITEM.to_string());
    pins
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(ids: &[&[u8]]) -> Vec<u8> {
        let mut pidl = Vec::new();
        for id in ids {
            pidl.extend_from_slice(&((id.len() + 2) as u16).to_le_bytes());
            pidl.extend_from_slice(id);
        }
        pidl.extend_from_slice(&[0, 0]);
        let mut e = vec![0u8];
        e.extend_from_slice(&(pidl.len() as u32).to_le_bytes());
        e.extend_from_slice(&pidl);
        e
    }

    #[test]
    fn splits_favorites_in_order() {
        let mut blob = entry(&[b"abc"]);
        blob.extend(entry(&[b"de", b"fghi"]));
        blob.push(0xFF);
        let v = split_favorites(&blob);
        assert_eq!(v.len(), 2);
        assert_eq!(v[0], &[5, 0, b'a', b'b', b'c', 0, 0][..]);
        assert_eq!(v[1].len(), 4 + 6 + 2);
    }

    #[test]
    fn skips_broken_entries_and_stops_at_truncation() {
        // an item size that runs past its entry is skipped; a length past the end stops the walk
        let mut blob = vec![0u8];
        blob.extend_from_slice(&4u32.to_le_bytes());
        blob.extend_from_slice(&[9, 0, 1, 1]);
        blob.extend(entry(&[b"ok"]));
        blob.push(0);
        blob.extend_from_slice(&100u32.to_le_bytes());
        blob.extend_from_slice(&[0, 0]);
        let v = split_favorites(&blob);
        assert_eq!(v, vec![&[4, 0, b'o', b'k', 0, 0][..]]);
        assert!(split_favorites(&[]).is_empty());
        assert!(split_favorites(&[0xFF]).is_empty());
    }

    #[test]
    fn apps_item_follows_explorer() {
        let v = with_apps_item(vec!["a.lnk".into(), EXPLORER.into(), "b.lnk".into()]);
        assert_eq!(v, vec!["a.lnk", EXPLORER, crate::config::APPS_ITEM, "b.lnk"]);
        assert_eq!(with_apps_item(vec!["a.lnk".into()])[0], crate::config::APPS_ITEM);
    }

    /// `cargo test this_pcs_taskbar_pins -- --ignored --nocapture` lists what a new dock would start with here.
    #[test]
    #[ignore]
    fn this_pcs_taskbar_pins() {
        for p in pinned() {
            println!("{p}");
        }
    }
}
