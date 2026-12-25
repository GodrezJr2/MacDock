//! Installed keyboard layouts, their short on-bar code, and the active layout of the foreground thread.

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Globalization::{
    GetLocaleInfoW, LOCALE_SENGLISHDISPLAYNAME, LOCALE_SISO639LANGNAME, LOCALE_SNATIVEDISPLAYNAME,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ActivateKeyboardLayout, GetKeyboardLayout, GetKeyboardLayoutList, ACTIVATE_KEYBOARD_LAYOUT_FLAGS, HKL,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetWindowThreadProcessId, IsWindow, PostMessageW, HWND_BROADCAST, WM_INPUTLANGCHANGEREQUEST,
};

#[derive(Clone, Debug)]
pub struct Layout {
    pub hkl: HKL,
    pub code: String,
    pub name: String,
}

fn bits(hkl: HKL) -> usize {
    hkl.0 as usize
}

fn langid_from_bits(bits: usize) -> u16 {
    (bits & 0xFFFF) as u16
}

pub fn langid(hkl: HKL) -> u16 {
    langid_from_bits(bits(hkl))
}

fn locale_info(langid: u16, kind: u32) -> String {
    if langid == 0 {
        return String::new();
    }
    let mut buf = [0u16; 128];
    let n = unsafe { GetLocaleInfoW(langid as u32, kind, Some(&mut buf)) };
    if n <= 1 {
        return String::new();
    }
    let len = (n as usize - 1).min(buf.len());
    String::from_utf16_lossy(&buf[..len])
}

/// Two-letter code shown on the bar: ISO 639-1, except Greek is "gr" as on the Windows indicator.
pub fn short_code(langid: u16) -> String {
    if langid == 0 {
        return "??".into();
    }
    let iso = locale_info(langid, LOCALE_SISO639LANGNAME).to_lowercase();
    let primary = langid & 0x03FF;
    if primary == 0x08 || iso == "el" {
        return "gr".into();
    }
    if iso.is_empty() {
        return "??".into();
    }
    iso
}

pub fn code_for(hkl: HKL) -> String {
    short_code(langid(hkl))
}

pub fn display_name(langid: u16) -> String {
    let native = locale_info(langid, LOCALE_SNATIVEDISPLAYNAME);
    if !native.is_empty() {
        return native;
    }
    let english = locale_info(langid, LOCALE_SENGLISHDISPLAYNAME);
    if !english.is_empty() {
        return english;
    }
    format!("0x{langid:04X}")
}

/// Every keyboard layout installed for the user, in the system's order (same list as the Windows indicator).
pub fn installed() -> Vec<Layout> {
    unsafe {
        let n = GetKeyboardLayoutList(None);
        if n <= 0 {
            return Vec::new();
        }
        let mut hkls = vec![HKL::default(); n as usize];
        let got = GetKeyboardLayoutList(Some(&mut hkls));
        if got <= 0 {
            return Vec::new();
        }
        hkls.truncate(got as usize);
        hkls.into_iter()
            .filter(|h| bits(*h) != 0)
            .map(|hkl| {
                let id = langid(hkl);
                Layout { hkl, code: short_code(id), name: display_name(id) }
            })
            .collect()
    }
}

/// The keyboard layout of the foreground window's thread (the one Windows' own indicator shows).
pub fn active() -> Option<HKL> {
    unsafe {
        let fg = GetForegroundWindow();
        let tid = if fg.0.is_null() { 0 } else { GetWindowThreadProcessId(fg, None) };
        let hkl = if tid != 0 { GetKeyboardLayout(tid) } else { GetKeyboardLayout(0) };
        (bits(hkl) != 0).then_some(hkl)
    }
}

/// Switch the input language: our thread (so the bar reflects it at once) and the target app's thread.
pub fn switch_to(hkl: HKL, target: HWND) {
    unsafe {
        let _ = ActivateKeyboardLayout(hkl, ACTIVATE_KEYBOARD_LAYOUT_FLAGS(0));
        let fg = GetForegroundWindow();
        let dst = if !target.0.is_null() && IsWindow(target).as_bool() {
            target
        } else if !fg.0.is_null() && IsWindow(fg).as_bool() {
            fg
        } else {
            HWND_BROADCAST
        };
        let _ = PostMessageW(dst, WM_INPUTLANGCHANGEREQUEST, WPARAM(0), LPARAM(hkl.0 as isize));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_codes_match_the_indicator() {
        assert_eq!(short_code(0x0409), "en");
        assert_eq!(short_code(0x0408), "gr");
        assert_eq!(short_code(0x0804), "zh");
        assert_eq!(short_code(0), "??");
    }

    #[test]
    fn hkl_language_id_is_the_low_word() {
        assert_eq!(langid_from_bits(0x0409_0409), 0x0409);
        assert_eq!(langid_from_bits(0x0408_0408), 0x0408);
    }

    #[test]
    fn installed_layouts_have_codes_and_names() {
        let list = installed();
        assert!(!list.is_empty(), "Windows always has at least one installed keyboard layout");
        for l in &list {
            assert!(!l.code.is_empty(), "code for {:?}", l.hkl);
            assert!(!l.name.is_empty(), "name for {:?}", l.hkl);
        }
        assert!(active().is_some());
    }
}
