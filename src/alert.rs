//! Shut Down and Restart confirmation: a centered sheet with the macOS alert layout and a 60-second countdown.
//! The countdown keeps running if the pointer moves. Cancel or Esc leaves the computer on. The blue button,
//! Return, or the timer reaching zero confirms.

use std::cell::RefCell;

use tiny_skia::{Color, FillRule, LineCap, Paint, PathBuilder, PixmapPaint, Stroke, Transform};
use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{SetFocus, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_ESCAPE, VK_RETURN};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::flyout::ACCENT;
use crate::gfx::{self, Font, Surface};

const MARGIN: f32 = 22.0;
const CARD_W: f32 = 300.0;
const RADIUS: f32 = 14.0;
const PAD_X: f32 = 22.0;
const PAD_TOP: f32 = 20.0;
const PAD_BOTTOM: f32 = 16.0;
const ICON: f32 = 46.0;
const TITLE_PX: f32 = 13.0;
const BODY_PX: f32 = 11.0;
const BTN_H: f32 = 28.0;
const BTN_GAP: f32 = 8.0;
const BTN_PAD: f32 = 14.0;
const BTN_MIN: f32 = 72.0;
/// macOS starts the shut down and restart dialogs at one minute.
const START_SECS: u32 = 60;
const TIMER_TICK: usize = 1;
const WM_MOUSELEAVE: u32 = 0x02A3;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    ShutDown,
    Restart,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Hit {
    Cancel,
    Confirm,
}

#[derive(Clone, Copy, Debug)]
struct Btn {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

impl Btn {
    fn contains(self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
}

#[derive(Clone, Copy, Debug)]
struct Layout {
    card_h: f32,
    cancel: Btn,
    confirm: Btn,
}

struct State {
    kind: Kind,
    left: u32,
    hover: Option<Hit>,
    pressed: Option<Hit>,
    result: Option<bool>,
    dirty: bool,
    dpi: f32,
    layout: Layout,
    title: Vec<String>,
    body_lines: usize,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut State) -> R) -> Option<R> {
    STATE.with(|s| s.try_borrow_mut().ok().and_then(|mut b| b.as_mut().map(f)))
}

/// Next remaining seconds, or `None` when the timer has run out and the action should proceed.
fn after_tick(left: u32) -> Option<u32> {
    if left <= 1 {
        None
    } else {
        Some(left - 1)
    }
}

fn title_key(kind: Kind) -> &'static str {
    match kind {
        Kind::ShutDown => "Are you sure you want to shut down your computer now?",
        Kind::Restart => "Are you sure you want to restart your computer now?",
    }
}

fn action_key(kind: Kind) -> &'static str {
    match kind {
        Kind::ShutDown => "Shut Down",
        Kind::Restart => "Restart",
    }
}

fn countdown_text(kind: Kind, left: u32) -> String {
    if left == 1 {
        let key = match kind {
            Kind::ShutDown => "If you do nothing, the computer will shut down automatically in 1 second.",
            Kind::Restart => "If you do nothing, the computer will restart automatically in 1 second.",
        };
        return crate::i18n::t(key).to_string();
    }
    let key = match kind {
        Kind::ShutDown => "If you do nothing, the computer will shut down automatically in {} seconds.",
        Kind::Restart => "If you do nothing, the computer will restart automatically in {} seconds.",
    };
    crate::i18n::fill(key, &left.to_string())
}

fn hit_button(layout: &Layout, x: f32, y: f32) -> Option<Hit> {
    if layout.confirm.contains(x, y) {
        Some(Hit::Confirm)
    } else if layout.cancel.contains(x, y) {
        Some(Hit::Cancel)
    } else {
        None
    }
}

fn button_width(label: &str, dpi: f32) -> f32 {
    let font = Font { face: gfx::ui_face(), px: (TITLE_PX * dpi).round() as i32, weight: 500 };
    let text = gfx::measure(label, font).0 as f32 / dpi;
    (text + BTN_PAD * 2.0).max(BTN_MIN)
}

fn wrap(s: &str, size: f32, weight: i32, max_w: f32, dpi: f32) -> Vec<String> {
    let font = Font { face: gfx::ui_face(), px: (size * dpi).round() as i32, weight };
    let width = |t: &str| gfx::measure(t, font).0 as f32 / dpi;
    let mut lines = Vec::new();
    let mut cur = String::new();
    for word in s.split_whitespace() {
        let next = if cur.is_empty() { word.to_string() } else { format!("{cur} {word}") };
        if width(&next) <= max_w {
            cur = next;
            continue;
        }
        if !cur.is_empty() {
            lines.push(std::mem::take(&mut cur));
        }
        // Chinese sentences can span several lines without a space.
        for ch in word.chars() {
            let prev = cur.len();
            cur.push(ch);
            if prev > 0 && width(&cur) > max_w {
                cur.truncate(prev);
                lines.push(std::mem::take(&mut cur));
                cur.push(ch);
            }
        }
    }
    if !cur.is_empty() {
        lines.push(cur);
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

fn line_h(size: f32, weight: i32, dpi: f32) -> f32 {
    let font = Font { face: gfx::ui_face(), px: (size * dpi).round() as i32, weight };
    gfx::measure("Ag", font).1 as f32 / dpi
}

fn layout_for(kind: Kind, dpi: f32) -> (Layout, Vec<String>, usize) {
    let max_w = CARD_W - PAD_X * 2.0;
    let title = wrap(crate::i18n::t(title_key(kind)), TITLE_PX, 600, max_w, dpi);
    // Reserve the taller of the opening line and the last second, so the card does not jump as the number shrinks.
    let body_lines = wrap(&countdown_text(kind, START_SECS), BODY_PX, 400, max_w, dpi)
        .len()
        .max(wrap(&countdown_text(kind, 1), BODY_PX, 400, max_w, dpi).len());
    let title_h = line_h(TITLE_PX, 600, dpi);
    let body_h = line_h(BODY_PX, 400, dpi);
    let cancel_w = button_width(crate::i18n::t("Cancel"), dpi);
    let confirm_w = button_width(crate::i18n::t(action_key(kind)), dpi);
    let buttons_y = PAD_TOP + ICON + 14.0 + title.len() as f32 * title_h + 8.0 + body_lines as f32 * body_h + 18.0;
    let card_h = buttons_y + BTN_H + PAD_BOTTOM;
    let confirm_x = CARD_W - PAD_X - confirm_w;
    let cancel_x = confirm_x - BTN_GAP - cancel_w;
    let layout = Layout {
        card_h,
        cancel: Btn { x: cancel_x, y: buttons_y, w: cancel_w, h: BTN_H },
        confirm: Btn { x: confirm_x, y: buttons_y, w: confirm_w, h: BTN_H },
    };
    (layout, title, body_lines)
}

/// Ask before shutting down or restarting. `true` means go ahead, including when the countdown reaches zero.
pub fn confirm(owner: HWND, kind: Kind, dpi: f64) -> bool {
    let dpi = if dpi >= 1.0 {
        dpi as f32
    } else {
        let d = unsafe { GetDpiForWindow(owner) };
        if d == 0 { 1.0 } else { d as f32 / 96.0 }
    };
    let (layout, title, body_lines) = layout_for(kind, dpi);
    let wpx = ((CARD_W + MARGIN * 2.0) * dpi).ceil() as i32;
    let hpx = ((layout.card_h + MARGIN * 2.0) * dpi).ceil() as i32;
    let (x, y) = center_on(owner, wpx, hpx);
    register();
    STATE.with(|s| {
        *s.borrow_mut() = Some(State {
            kind,
            left: START_SECS,
            hover: None,
            pressed: None,
            result: None,
            dirty: true,
            dpi,
            layout,
            title,
            body_lines,
        })
    });
    let Some(mut surface) = Surface::new(wpx as u32, hpx as u32) else {
        STATE.with(|s| *s.borrow_mut() = None);
        return false;
    };
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            w!("MacDockAlert"),
            w!("MacDock"),
            WS_POPUP,
            x,
            y,
            wpx,
            hpx,
            HWND::default(),
            HMENU::default(),
            GetModuleHandleW(None).unwrap_or_default(),
            None,
        )
    };
    let Ok(hwnd) = hwnd else {
        STATE.with(|s| *s.borrow_mut() = None);
        return false;
    };
    let mut confirmed = false;
    unsafe {
        let draw = |surface: &mut Surface| {
            paint(surface);
            surface.present(hwnd, x, y);
        };
        draw(&mut surface);
        let _ = ShowWindow(hwnd, SW_SHOW);
        let previous = GetForegroundWindow();
        let _ = SetForegroundWindow(hwnd);
        let _ = SetFocus(hwnd);
        let _ = SetTimer(hwnd, TIMER_TICK, 1000, None);
        let mut msg = MSG::default();
        loop {
            if let Some(done) = with(|st| st.result).flatten() {
                confirmed = done;
                break;
            }
            if !GetMessageW(&mut msg, HWND::default(), 0, 0).as_bool() {
                PostQuitMessage(msg.wParam.0 as i32);
                break;
            }
            if msg.message == WM_KEYDOWN {
                msg.hwnd = hwnd;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
            if with(|st| st.dirty).unwrap_or(false) {
                with(|st| st.dirty = false);
                draw(&mut surface);
            }
        }
        let _ = KillTimer(hwnd, TIMER_TICK);
        if GetForegroundWindow() == hwnd && IsWindow(previous).as_bool() {
            let _ = SetForegroundWindow(previous);
        }
        let _ = DestroyWindow(hwnd);
        if !owner.0.is_null() {
            crate::ensure_no_activate(owner);
        }
    }
    STATE.with(|s| *s.borrow_mut() = None);
    confirmed
}

fn center_on(owner: HWND, w: i32, h: i32) -> (i32, i32) {
    unsafe {
        let mon = MonitorFromWindow(owner, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if GetMonitorInfoW(mon, &mut mi).as_bool() {
            let r = mi.rcMonitor;
            let x = r.left + (r.right - r.left - w) / 2;
            let y = r.top + (r.bottom - r.top - h) / 2;
            (x, y)
        } else {
            (0, 0)
        }
    }
}

fn client_hit(st: &State, x: i32, y: i32) -> Option<Hit> {
    let cx = x as f32 / st.dpi - MARGIN;
    let cy = y as f32 / st.dpi - MARGIN;
    hit_button(&st.layout, cx, cy)
}

unsafe extern "system" fn wndproc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let (x, y) = ((lp.0 & 0xFFFF) as i16 as i32, ((lp.0 >> 16) & 0xFFFF) as i16 as i32);
    match msg {
        WM_MOUSEMOVE => {
            let mut tme = TRACKMOUSEEVENT {
                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: h,
                dwHoverTime: 0,
            };
            let _ = TrackMouseEvent(&mut tme);
            with(|st| {
                let hover = client_hit(st, x, y);
                if st.hover != hover {
                    st.hover = hover;
                    st.dirty = true;
                }
            });
        }
        WM_MOUSELEAVE => {
            with(|st| {
                if st.hover.is_some() {
                    st.hover = None;
                    st.dirty = true;
                }
            });
        }
        WM_LBUTTONDOWN => {
            with(|st| st.pressed = client_hit(st, x, y));
        }
        WM_LBUTTONUP => {
            with(|st| {
                let hit = client_hit(st, x, y);
                if hit.is_some() && hit == st.pressed {
                    st.result = Some(hit == Some(Hit::Confirm));
                }
                st.pressed = None;
            });
        }
        WM_KEYDOWN => {
            let k = wp.0 as u16;
            with(|st| {
                if k == VK_ESCAPE.0 {
                    st.result = Some(false);
                } else if k == VK_RETURN.0 {
                    st.result = Some(true);
                }
            });
        }
        WM_TIMER if wp.0 == TIMER_TICK => {
            with(|st| {
                if st.result.is_some() {
                    return;
                }
                match after_tick(st.left) {
                    Some(next) => {
                        st.left = next;
                        st.dirty = true;
                    }
                    None => st.result = Some(true),
                }
            });
        }
        _ => {}
    }
    DefWindowProcW(h, msg, wp, lp)
}

fn register() {
    use std::sync::Once;
    static ONCE: Once = Once::new();
    ONCE.call_once(|| unsafe {
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: GetModuleHandleW(None).unwrap_or_default().into(),
            lpszClassName: w!("MacDockAlert"),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            ..Default::default()
        };
        RegisterClassW(&wc);
    });
}

struct Theme {
    card: (u8, u8, u8, u8),
    stroke: (u8, u8, u8, u8),
    title: (u8, u8, u8),
    body: (u8, u8, u8),
    icon: (u8, u8, u8, u8),
    cancel: (u8, u8, u8, u8),
    cancel_hover: (u8, u8, u8, u8),
    cancel_text: (u8, u8, u8),
}

fn theme() -> Theme {
    if crate::sysctl::system_dark() {
        Theme {
            card: (0x2C, 0x2C, 0x2E, 0xF5),
            stroke: (255, 255, 255, 0x28),
            title: (0xF5, 0xF5, 0xF7),
            body: (0xAE, 0xAE, 0xB2),
            icon: (0x63, 0x63, 0x66, 255),
            cancel: (0x3A, 0x3A, 0x3C, 255),
            cancel_hover: (0x48, 0x48, 0x4A, 255),
            cancel_text: (0xF5, 0xF5, 0xF7),
        }
    } else {
        Theme {
            card: (255, 255, 255, 0xF7),
            stroke: (0, 0, 0, 0x14),
            title: (0x1D, 0x1D, 0x1F),
            body: (0x6E, 0x6E, 0x73),
            icon: (0xAE, 0xAE, 0xB2, 255),
            cancel: (0xE8, 0xE8, 0xED, 255),
            cancel_hover: (0xDC, 0xDC, 0xE2, 255),
            cancel_text: (0x1D, 0x1D, 0x1F),
        }
    }
}

fn paint(sf: &mut Surface) {
    let Some((kind, left, hover, dpi, layout, title, body_lines)) = with(|st| {
        (st.kind, st.left, st.hover, st.dpi, st.layout, st.title.clone(), st.body_lines)
    }) else {
        return;
    };
    let theme = theme();
    let mut pm = sf.pixmap();
    pm.fill(Color::TRANSPARENT);
    let base = Transform::from_scale(dpi, dpi);
    let Some(panel) = gfx::rrect(MARGIN, MARGIN, CARD_W, layout.card_h, RADIUS) else { return };
    if let Some(sp) = panel.clone().transform(base.pre_translate(0.0, 6.0)) {
        if let Some((sh, ox, oy)) = gfx::shadow(&sp, 16.0 * dpi / 2.0, (0, 0, 0, 0x55)) {
            pm.draw_pixmap(ox.round() as i32, oy.round() as i32, sh.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
        }
    }
    let mut paint = Paint::default();
    paint.anti_alias = true;
    paint.blend_mode = tiny_skia::BlendMode::Clear;
    pm.fill_path(&panel, &paint, FillRule::Winding, base, None);
    paint.blend_mode = tiny_skia::BlendMode::SourceOver;
    paint.set_color(Color::from_rgba8(theme.card.2, theme.card.1, theme.card.0, theme.card.3));
    pm.fill_path(&panel, &paint, FillRule::Winding, base, None);
    paint.set_color(Color::from_rgba8(theme.stroke.2, theme.stroke.1, theme.stroke.0, theme.stroke.3));
    pm.stroke_path(&panel, &paint, &Stroke { width: 0.8, ..Default::default() }, base, None);

    let icon_cx = MARGIN + CARD_W / 2.0;
    let icon_cy = MARGIN + PAD_TOP + ICON / 2.0;
    fill_circle(&mut pm, icon_cx * dpi, icon_cy * dpi, (ICON / 2.0) * dpi, theme.icon);
    power_glyph(&mut pm, icon_cx * dpi, icon_cy * dpi, 9.0 * dpi, dpi);

    let title_h = line_h(TITLE_PX, 600, dpi);
    let mut y = MARGIN + PAD_TOP + ICON + 14.0;
    for line in &title {
        draw_centered(&mut pm, line, TITLE_PX, 600, theme.title, MARGIN, y, CARD_W, dpi);
        y += title_h;
    }
    y += 8.0;
    let body = wrap(&countdown_text(kind, left), BODY_PX, 400, CARD_W - PAD_X * 2.0, dpi);
    let body_h = line_h(BODY_PX, 400, dpi);
    // Keep the buttons still: draw the current lines inside the reserved block.
    let body_top = y + (body_lines.saturating_sub(body.len()) as f32) * body_h / 2.0;
    for (i, line) in body.iter().enumerate() {
        draw_centered(&mut pm, line, BODY_PX, 400, theme.body, MARGIN, body_top + i as f32 * body_h, CARD_W, dpi);
    }

    let cancel_fill = if hover == Some(Hit::Cancel) { theme.cancel_hover } else { theme.cancel };
    let confirm_fill = if hover == Some(Hit::Confirm) { (0x30, 0x98, 0xFF, 255) } else { (ACCENT.0, ACCENT.1, ACCENT.2, 255) };
    draw_button(&mut pm, layout.cancel, MARGIN, dpi, cancel_fill, crate::i18n::t("Cancel"), theme.cancel_text);
    draw_button(&mut pm, layout.confirm, MARGIN, dpi, confirm_fill, crate::i18n::t(action_key(kind)), (255, 255, 255));
}

fn fill_circle(pm: &mut tiny_skia::PixmapMut<'_>, cx: f32, cy: f32, r: f32, c: (u8, u8, u8, u8)) {
    let mut pb = PathBuilder::new();
    pb.push_circle(cx, cy, r);
    let Some(path) = pb.finish() else { return };
    let mut paint = Paint::default();
    paint.anti_alias = true;
    paint.set_color(Color::from_rgba8(c.2, c.1, c.0, c.3));
    pm.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
}

fn power_glyph(pm: &mut tiny_skia::PixmapMut<'_>, cx: f32, cy: f32, r: f32, dpi: f32) {
    let mut pb = PathBuilder::new();
    // Gap at the top, the way the macOS power glyph is drawn.
    let start = 40.0f32.to_radians();
    let end = 320.0f32.to_radians();
    let steps = 28;
    for i in 0..=steps {
        let a = start + (end - start) * (i as f32 / steps as f32);
        let x = cx + r * a.sin();
        let y = cy - r * a.cos();
        if i == 0 {
            pb.move_to(x, y);
        } else {
            pb.line_to(x, y);
        }
    }
    let Some(arc) = pb.finish() else { return };
    let mut stem = PathBuilder::new();
    stem.move_to(cx, cy - r * 1.05);
    stem.line_to(cx, cy - r * 0.05);
    let Some(stem) = stem.finish() else { return };
    let mut paint = Paint::default();
    paint.anti_alias = true;
    paint.set_color(Color::from_rgba8(255, 255, 255, 255));
    let stroke = Stroke { width: 2.1 * dpi, line_cap: LineCap::Round, ..Default::default() };
    pm.stroke_path(&arc, &paint, &stroke, Transform::identity(), None);
    pm.stroke_path(&stem, &paint, &stroke, Transform::identity(), None);
}

fn draw_centered(pm: &mut tiny_skia::PixmapMut<'_>, s: &str, size: f32, weight: i32, rgb: (u8, u8, u8), left: f32, top: f32, width: f32, dpi: f32) {
    let font = Font { face: gfx::ui_face(), px: (size * dpi).round() as i32, weight };
    let Some(img) = gfx::text_ex(s, font, rgb) else { return };
    let x = ((left + (width - img.width() as f32 / dpi) / 2.0) * dpi).round() as i32;
    let y = (top * dpi).round() as i32;
    pm.draw_pixmap(x, y, img.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
}

fn draw_button(pm: &mut tiny_skia::PixmapMut<'_>, btn: Btn, origin: f32, dpi: f32, fill: (u8, u8, u8, u8), label: &str, text: (u8, u8, u8)) {
    let x = (origin + btn.x) * dpi;
    let y = (origin + btn.y) * dpi;
    let Some(path) = gfx::rrect(x, y, btn.w * dpi, btn.h * dpi, 8.0 * dpi) else { return };
    let mut paint = Paint::default();
    paint.anti_alias = true;
    paint.set_color(Color::from_rgba8(fill.2, fill.1, fill.0, fill.3));
    pm.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
    let font = Font { face: gfx::ui_face(), px: (TITLE_PX * dpi).round() as i32, weight: 500 };
    let Some(img) = gfx::text_ex(label, font, text) else { return };
    let tx = (x + (btn.w * dpi - img.width() as f32) / 2.0).round() as i32;
    let ty = (y + (btn.h * dpi - img.height() as f32) / 2.0).round() as i32;
    pm.draw_pixmap(tx, ty, img.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Layout {
        Layout {
            card_h: 200.0,
            cancel: Btn { x: 120.0, y: 150.0, w: 72.0, h: 28.0 },
            confirm: Btn { x: 200.0, y: 150.0, w: 84.0, h: 28.0 },
        }
    }

    #[test]
    fn buttons_hit_cancel_and_confirm() {
        let layout = sample();
        assert_eq!(hit_button(&layout, 156.0, 164.0), Some(Hit::Cancel));
        assert_eq!(hit_button(&layout, 240.0, 164.0), Some(Hit::Confirm));
        assert_eq!(hit_button(&layout, 150.0, 40.0), None);
        assert_eq!(hit_button(&layout, 10.0, 164.0), None);
    }

    #[test]
    fn countdown_starts_at_sixty_and_confirms_at_zero() {
        let mut left = START_SECS;
        assert_eq!(left, 60);
        for expect in (1..60).rev() {
            left = after_tick(left).expect("still counting");
            assert_eq!(left, expect);
        }
        assert_eq!(left, 1);
        assert_eq!(after_tick(left), None);
    }

    #[test]
    fn one_second_uses_the_singular() {
        crate::i18n::set("en");
        let shut = countdown_text(Kind::ShutDown, 1);
        let restart = countdown_text(Kind::Restart, 1);
        assert!(shut.contains("1 second"), "{shut}");
        assert!(!shut.contains("1 seconds"), "{shut}");
        assert!(restart.contains("1 second"), "{restart}");
        assert!(countdown_text(Kind::ShutDown, 60).contains("60 seconds"));
        assert!(countdown_text(Kind::Restart, 48).contains("48 seconds"));
    }
}
