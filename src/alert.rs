//! Centered alert sheet in the macOS layout. Shut Down and Restart add a 60-second countdown: the count keeps
//! running if the pointer moves, Cancel or Esc leaves the computer on, and the blue button, Return, or zero
//! confirms. Other prompts use the same sheet with one, two, or three buttons and no timer.

use std::cell::RefCell;

use tiny_skia::{Color, FillRule, LineCap, Paint, PathBuilder, PixmapPaint, Stroke, Transform};
use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromPoint, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{SetFocus, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_ESCAPE, VK_RETURN};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::flyout::ACCENT;
use crate::gfx::{self, Font, Surface};

const MARGIN: f32 = 22.0;
const CARD_W: f32 = 300.0;
const CARD_MAX: f32 = 420.0;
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

/// What the user chose. `Alternate` is the middle button on a three-button sheet.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Answer {
    Cancel,
    Alternate,
    Confirm,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mark {
    Power,
    Question,
    Info,
    Warning,
}

#[derive(Clone)]
struct Button {
    label: String,
    answer: Answer,
    primary: bool,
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

#[derive(Clone, Debug)]
struct Placed {
    btn: Btn,
    answer: Answer,
    primary: bool,
    label: String,
}

#[derive(Clone, Debug)]
struct Layout {
    card_w: f32,
    card_h: f32,
    buttons: Vec<Placed>,
}

struct State {
    mark: Mark,
    countdown: Option<Kind>,
    left: u32,
    hover: Option<usize>,
    pressed: Option<usize>,
    result: Option<Answer>,
    dirty: bool,
    dpi: f32,
    layout: Layout,
    title: Vec<String>,
    body: String,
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

fn hit_button(layout: &Layout, x: f32, y: f32) -> Option<usize> {
    layout.buttons.iter().position(|b| b.btn.contains(x, y))
}

fn button_width(label: &str, dpi: f32) -> f32 {
    let font = Font { face: gfx::ui_face(), px: (TITLE_PX * dpi).round() as i32, weight: 500 };
    let text = gfx::measure(label, font).0 as f32 / dpi;
    (text + BTN_PAD * 2.0).max(BTN_MIN)
}

fn wrap(s: &str, size: f32, weight: i32, max_w: f32, dpi: f32) -> Vec<String> {
    let mut lines = Vec::new();
    for (i, para) in s.split('\n').enumerate() {
        if i > 0 && para.is_empty() {
            lines.push(String::new());
            continue;
        }
        if para.is_empty() {
            continue;
        }
        lines.extend(wrap_para(para, size, weight, max_w, dpi));
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

fn wrap_para(s: &str, size: f32, weight: i32, max_w: f32, dpi: f32) -> Vec<String> {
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

fn card_width(buttons: &[Button], dpi: f32) -> f32 {
    let mut row = 0.0;
    for (i, b) in buttons.iter().enumerate() {
        if i > 0 {
            row += BTN_GAP;
        }
        row += button_width(&b.label, dpi);
    }
    (row + PAD_X * 2.0).max(CARD_W).min(CARD_MAX)
}

fn layout_sheet(title: &str, body: &str, body_lines: Option<usize>, buttons: &[Button], dpi: f32) -> (Layout, Vec<String>, usize) {
    let card_w = card_width(buttons, dpi);
    let max_w = card_w - PAD_X * 2.0;
    let title_lines = wrap(title, TITLE_PX, 600, max_w, dpi);
    let body_lines = body_lines.unwrap_or_else(|| if body.is_empty() { 0 } else { wrap(body, BODY_PX, 400, max_w, dpi).len() });
    let title_h = line_h(TITLE_PX, 600, dpi);
    let body_h = line_h(BODY_PX, 400, dpi);
    let body_gap = if body_lines == 0 { 0.0 } else { 8.0 + body_lines as f32 * body_h };
    let buttons_y = PAD_TOP + ICON + 14.0 + title_lines.len() as f32 * title_h + body_gap + 18.0;
    let card_h = buttons_y + BTN_H + PAD_BOTTOM;
    let widths: Vec<f32> = buttons.iter().map(|b| button_width(&b.label, dpi)).collect();
    let row: f32 = widths.iter().sum::<f32>() + BTN_GAP * (buttons.len().saturating_sub(1) as f32);
    let mut x = card_w - PAD_X - row;
    let mut placed = Vec::new();
    for (b, w) in buttons.iter().zip(widths) {
        placed.push(Placed {
            btn: Btn { x, y: buttons_y, w, h: BTN_H },
            answer: b.answer,
            primary: b.primary,
            label: b.label.clone(),
        });
        x += w + BTN_GAP;
    }
    (Layout { card_w, card_h, buttons: placed }, title_lines, body_lines)
}

fn scale(owner: HWND, dpi: f64) -> f32 {
    if dpi >= 1.0 {
        dpi as f32
    } else {
        let d = unsafe { GetDpiForWindow(owner) };
        if d == 0 { 1.0 } else { d as f32 / 96.0 }
    }
}

/// Ask before shutting down or restarting. `true` means go ahead, including when the countdown reaches zero.
pub fn confirm(owner: HWND, kind: Kind, dpi: f64) -> bool {
    let buttons = vec![
        Button { label: crate::i18n::t("Cancel").to_string(), answer: Answer::Cancel, primary: false },
        Button { label: crate::i18n::t(action_key(kind)).to_string(), answer: Answer::Confirm, primary: true },
    ];
    show(owner, dpi, Mark::Power, crate::i18n::t(title_key(kind)), "", Some(kind), buttons) == Answer::Confirm
}

/// Two buttons. `true` when the primary button is chosen. Esc and Cancel return false.
pub fn ask(owner: HWND, dpi: f64, title: &str, body: &str, cancel: &str, confirm: &str) -> bool {
    let buttons = vec![
        Button { label: cancel.to_string(), answer: Answer::Cancel, primary: false },
        Button { label: confirm.to_string(), answer: Answer::Confirm, primary: true },
    ];
    show(owner, dpi, Mark::Question, title, body, None, buttons) == Answer::Confirm
}

/// Three buttons, left to right: cancel, the middle choice, and the primary action.
pub fn choose(owner: HWND, dpi: f64, title: &str, body: &str, cancel: &str, alternate: &str, confirm: &str) -> Answer {
    let buttons = vec![
        Button { label: cancel.to_string(), answer: Answer::Cancel, primary: false },
        Button { label: alternate.to_string(), answer: Answer::Alternate, primary: false },
        Button { label: confirm.to_string(), answer: Answer::Confirm, primary: true },
    ];
    show(owner, dpi, Mark::Question, title, body, None, buttons)
}

/// One OK button. A blank line in `message` splits the bold title from the rest.
pub fn inform(owner: HWND, dpi: f64, message: &str, warning: bool) {
    let (title, body) = match message.split_once("\n\n") {
        Some((title, body)) => (title, body),
        None => (message, ""),
    };
    let buttons = vec![Button { label: crate::i18n::t("OK").to_string(), answer: Answer::Confirm, primary: true }];
    let mark = if warning { Mark::Warning } else { Mark::Info };
    let _ = show(owner, dpi, mark, title, body, None, buttons);
}

fn show(owner: HWND, dpi: f64, mark: Mark, title: &str, body: &str, countdown: Option<Kind>, buttons: Vec<Button>) -> Answer {
    let dpi = scale(owner, dpi);
    let reserved = countdown.map(|kind| {
        let card_w = card_width(&buttons, dpi);
        let max_w = card_w - PAD_X * 2.0;
        wrap(&countdown_text(kind, START_SECS), BODY_PX, 400, max_w, dpi)
            .len()
            .max(wrap(&countdown_text(kind, 1), BODY_PX, 400, max_w, dpi).len())
    });
    let body_text = match countdown {
        Some(kind) => countdown_text(kind, START_SECS),
        None => body.to_string(),
    };
    let (layout, title, body_lines) = layout_sheet(title, &body_text, reserved, &buttons, dpi);
    let wpx = ((layout.card_w + MARGIN * 2.0) * dpi).ceil() as i32;
    let hpx = ((layout.card_h + MARGIN * 2.0) * dpi).ceil() as i32;
    let (x, y) = center_on(owner, wpx, hpx);
    register();
    STATE.with(|s| {
        *s.borrow_mut() = Some(State {
            mark,
            countdown,
            left: START_SECS,
            hover: None,
            pressed: None,
            result: None,
            dirty: true,
            dpi,
            layout,
            title,
            body: body_text,
            body_lines,
        })
    });
    let Some(mut surface) = Surface::new(wpx as u32, hpx as u32) else {
        STATE.with(|s| *s.borrow_mut() = None);
        return Answer::Cancel;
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
        return Answer::Cancel;
    };
    let mut answer = Answer::Cancel;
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
        if countdown.is_some() {
            let _ = SetTimer(hwnd, TIMER_TICK, 1000, None);
        }
        let mut msg = MSG::default();
        loop {
            if let Some(done) = with(|st| st.result).flatten() {
                answer = done;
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
        if countdown.is_some() {
            let _ = KillTimer(hwnd, TIMER_TICK);
        }
        if GetForegroundWindow() == hwnd && IsWindow(previous).as_bool() {
            let _ = SetForegroundWindow(previous);
        }
        let _ = DestroyWindow(hwnd);
        if !owner.0.is_null() {
            crate::ensure_no_activate(owner);
        }
    }
    STATE.with(|s| *s.borrow_mut() = None);
    answer
}

fn center_on(owner: HWND, w: i32, h: i32) -> (i32, i32) {
    unsafe {
        let mon = if owner.0.is_null() {
            MonitorFromPoint(windows::Win32::Foundation::POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY)
        } else {
            MonitorFromWindow(owner, MONITOR_DEFAULTTONEAREST)
        };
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

fn client_hit(st: &State, x: i32, y: i32) -> Option<usize> {
    let cx = x as f32 / st.dpi - MARGIN;
    let cy = y as f32 / st.dpi - MARGIN;
    hit_button(&st.layout, cx, cy)
}

fn escape_answer(st: &State) -> Answer {
    if st.layout.buttons.iter().any(|b| b.answer == Answer::Cancel) {
        Answer::Cancel
    } else {
        Answer::Confirm
    }
}

fn primary_answer(st: &State) -> Answer {
    st.layout.buttons.iter().find(|b| b.primary).map(|b| b.answer).unwrap_or(Answer::Confirm)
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
                if let Some(i) = hit.filter(|i| st.pressed == Some(*i)) {
                    st.result = st.layout.buttons.get(i).map(|b| b.answer);
                }
                st.pressed = None;
            });
        }
        WM_KEYDOWN => {
            let k = wp.0 as u16;
            with(|st| {
                if k == VK_ESCAPE.0 {
                    st.result = Some(escape_answer(st));
                } else if k == VK_RETURN.0 {
                    st.result = Some(primary_answer(st));
                }
            });
        }
        WM_TIMER if wp.0 == TIMER_TICK => {
            with(|st| {
                if st.result.is_some() || st.countdown.is_none() {
                    return;
                }
                match after_tick(st.left) {
                    Some(next) => {
                        st.left = next;
                        st.dirty = true;
                    }
                    None => st.result = Some(Answer::Confirm),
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
    let Some((mark, countdown, left, hover, dpi, layout, title, body, body_lines)) = with(|st| {
        (st.mark, st.countdown, st.left, st.hover, st.dpi, st.layout.clone(), st.title.clone(), st.body.clone(), st.body_lines)
    }) else {
        return;
    };
    let theme = theme();
    let mut pm = sf.pixmap();
    pm.fill(Color::TRANSPARENT);
    let base = Transform::from_scale(dpi, dpi);
    let card_w = layout.card_w;
    let Some(panel) = gfx::rrect(MARGIN, MARGIN, card_w, layout.card_h, RADIUS) else { return };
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

    let icon_cx = MARGIN + card_w / 2.0;
    let icon_cy = MARGIN + PAD_TOP + ICON / 2.0;
    fill_circle(&mut pm, icon_cx * dpi, icon_cy * dpi, (ICON / 2.0) * dpi, theme.icon);
    match mark {
        Mark::Power => power_glyph(&mut pm, icon_cx * dpi, icon_cy * dpi, 9.0 * dpi, dpi),
        Mark::Question => mark_glyph(&mut pm, "?", icon_cx, icon_cy, dpi),
        Mark::Info => mark_glyph(&mut pm, "i", icon_cx, icon_cy, dpi),
        Mark::Warning => mark_glyph(&mut pm, "!", icon_cx, icon_cy, dpi),
    }

    let title_h = line_h(TITLE_PX, 600, dpi);
    let mut y = MARGIN + PAD_TOP + ICON + 14.0;
    for line in &title {
        draw_centered(&mut pm, line, TITLE_PX, 600, theme.title, MARGIN, y, card_w, dpi);
        y += title_h;
    }
    if body_lines > 0 {
        y += 8.0;
        let text = match countdown {
            Some(kind) => countdown_text(kind, left),
            None => body,
        };
        let lines = wrap(&text, BODY_PX, 400, card_w - PAD_X * 2.0, dpi);
        let body_h = line_h(BODY_PX, 400, dpi);
        // Keep the buttons still: draw the current lines inside the reserved block.
        let body_top = y + (body_lines.saturating_sub(lines.len()) as f32) * body_h / 2.0;
        for (i, line) in lines.iter().enumerate() {
            draw_centered(&mut pm, line, BODY_PX, 400, theme.body, MARGIN, body_top + i as f32 * body_h, card_w, dpi);
        }
    }

    for (i, placed) in layout.buttons.iter().enumerate() {
        let hover_on = hover == Some(i);
        let (fill, text) = if placed.primary {
            let fill = if hover_on { (0x30, 0x98, 0xFF, 255) } else { (ACCENT.0, ACCENT.1, ACCENT.2, 255) };
            (fill, (255, 255, 255))
        } else {
            let fill = if hover_on { theme.cancel_hover } else { theme.cancel };
            (fill, theme.cancel_text)
        };
        draw_button(&mut pm, placed.btn, MARGIN, dpi, fill, &placed.label, text);
    }
}

fn mark_glyph(pm: &mut tiny_skia::PixmapMut<'_>, glyph: &str, cx: f32, cy: f32, dpi: f32) {
    let font = Font { face: gfx::ui_face(), px: (22.0 * dpi).round() as i32, weight: 600 };
    let Some(img) = gfx::text_ex(glyph, font, (255, 255, 255)) else { return };
    let x = (cx * dpi - img.width() as f32 / 2.0).round() as i32;
    let y = (cy * dpi - img.height() as f32 / 2.0).round() as i32;
    pm.draw_pixmap(x, y, img.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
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

    fn placed(x: f32, answer: Answer, primary: bool) -> Placed {
        Placed {
            btn: Btn { x, y: 150.0, w: 72.0, h: 28.0 },
            answer,
            primary,
            label: String::new(),
        }
    }

    fn sample() -> Layout {
        Layout {
            card_w: 300.0,
            card_h: 200.0,
            buttons: vec![
                placed(40.0, Answer::Cancel, false),
                placed(120.0, Answer::Alternate, false),
                placed(200.0, Answer::Confirm, true),
            ],
        }
    }

    #[test]
    fn buttons_hit_cancel_alternate_and_confirm() {
        let layout = sample();
        assert_eq!(hit_button(&layout, 70.0, 164.0).map(|i| layout.buttons[i].answer), Some(Answer::Cancel));
        assert_eq!(hit_button(&layout, 150.0, 164.0).map(|i| layout.buttons[i].answer), Some(Answer::Alternate));
        assert_eq!(hit_button(&layout, 230.0, 164.0).map(|i| layout.buttons[i].answer), Some(Answer::Confirm));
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
