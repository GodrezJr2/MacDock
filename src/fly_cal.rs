//! The clock extra: a month calendar (today marked, arrows step months, the title jumps back to today) with
//! rows for the notification centre and the date & time settings.

use windows::Win32::System::SystemInformation::GetLocalTime;
pub(crate) mod chinese;

use crate::flyout::{white, Cmd, Content, Ui, ACCENT4};

const CELL: f32 = 36.0;
const ID_PREV: u32 = 1;
const ID_NEXT: u32 = 2;
const ID_TITLE: u32 = 3;
const ID_NOTIF: u32 = 4;
const ID_SETTINGS: u32 = 5;

const MONTHS: [&str; 12] = [
    "January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December",
];
const DAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];

fn leap(y: i32) -> bool {
    (y % 4 == 0 && y % 100 != 0) || y % 400 == 0
}

fn days_in(y: i32, m: i32) -> i32 {
    [31, if leap(y) { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31][(m - 1) as usize]
}

/// 0 = Sunday (Sakamoto).
fn weekday(y: i32, m: i32, d: i32) -> i32 {
    const T: [i32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    let y = if m < 3 { y - 1 } else { y };
    (y + y / 4 - y / 100 + y / 400 + T[(m - 1) as usize] + d).rem_euclid(7)
}

fn today() -> (i32, i32, i32) {
    let t = unsafe { GetLocalTime() };
    (t.wYear as i32, t.wMonth as i32, t.wDay as i32)
}

/// Days from today to the next 25 December (0 on the day itself).
pub fn days_to_christmas(y: i32, m: i32, d: i32) -> i32 {
    let day_of_year = |y: i32, m: i32, d: i32| (1..m).map(|k| days_in(y, k)).sum::<i32>() + d;
    let today = day_of_year(y, m, d);
    let xmas = day_of_year(y, 12, 25);
    if today <= xmas {
        xmas - today
    } else {
        (if leap(y) { 366 } else { 365 }) - today + day_of_year(y + 1, 12, 25)
    }
}

/// The countdown line under the date while the Christmas theme is on.
pub fn christmas_line(y: i32, m: i32, d: i32) -> String {
    use crate::i18n::t;
    match days_to_christmas(y, m, d) {
        0 => t("Merry Christmas!").to_string(),
        1 => t("1 day until Christmas").to_string(),
        n if crate::i18n::lang() == crate::i18n::Lang::ZhCn => format!("距圣诞节还有 {n} 天"),
        n => format!("{n} {}", t("days until Christmas")),
    }
}

const XMAS_RED: (u8, u8, u8, u8) = (0xFF, 0x5A, 0x4F, 0xFF); // a warm red

pub struct CalFly {
    year: i32,
    month: i32,
    festive: bool,
}

impl CalFly {
    pub fn new() -> CalFly {
        let (y, m, _) = today();
        CalFly { year: y, month: m, festive: crate::config::Config::load().festive() }
    }

    fn step(&mut self, by: i32) {
        let i = self.year * 12 + (self.month - 1) + by;
        self.year = i.div_euclid(12);
        self.month = i.rem_euclid(12) + 1;
    }
}

impl Content for CalFly {
    fn width(&self) -> f32 {
        7.0 * CELL + 2.0 * 14.0 + 2.0 * 13.0
    }

    /// the day can roll over while open
    fn period_ms(&self) -> u32 {
        30_000
    }

    fn draw(&mut self, ui: &mut Ui) -> f32 {
        let w = ui.w;
        let (ty, tm, td) = today();

        // today in full
        let weekday_index = weekday(ty, tm, td) as usize;
        let wd = DAYS[weekday_index];
        let chinese = crate::i18n::lang() == crate::i18n::Lang::ZhCn;
        let heads = if chinese { ["日", "一", "二", "三", "四", "五", "六"] } else { ["S", "M", "T", "W", "T", "F", "S"] };
        let date = if chinese { format!("{ty}年{tm}月{td}日 星期{}", heads[weekday_index]) } else { format!("{wd}, {td} {} {ty}", MONTHS[(tm - 1) as usize]) };
        ui.text_mid(2.0, 9.0, &date, 13.0, 600, white(0xF2), w - 4.0);
        let mut y = 26.0;
        if let Some(info) = chinese::day(crate::i18n::lang(), ty, tm, td) {
            ui.text_mid(2.0, y + 1.0, &info.lunar, 12.0, 400, white(0xBC), w - 4.0);
            let mut x = 10.0 + ui.text_w(&info.lunar, 12.0, 400);
            for (name, color) in &info.events {
                ui.text_mid(x, y + 1.0, name, 12.0, 600, color.ink(), w-x);
                x += ui.text_w(name,12.0,600) + 6.0;
            }
            if let Some((mark, color)) = info.schedule {
                let label = if mark == "班" { "调休上班" } else { "放假" };
                ui.text_mid(w-ui.text_w(label,12.0,600)-2.0,9.0,label,12.0,600,color.ink(),0.0);
            }
            y += 18.0;
        }
        if self.festive {
            ui.text_mid(2.0, y + 2.0, &christmas_line(ty, tm, td), 12.0, 500, XMAS_RED, w - 4.0);
            y += 18.0;
        }
        ui.divider(y);
        y += 10.0;

        // month title (click = back to today) and arrows
        let title = if chinese { format!("{}年{}月", self.year, self.month) } else { format!("{} {}", MONTHS[(self.month - 1) as usize], self.year) };
        let tw = ui.text_w(&title, 14.0, 600);
        let away = (self.year, self.month) != (ty, tm);
        if ui.hit(ID_TITLE, 0.0, y, tw + 12.0, 26.0) && away {
            ui.fill(0.0, y, tw + 12.0, 26.0, 7.0, white(0x1E));
        }
        ui.text_mid(6.0, y + 13.0, &title, 14.0, 600, if away { ACCENT4 } else { white(0xF2) }, 0.0);
        for (id, x, g) in [(ID_PREV, w - 56.0, '\u{E76B}'), (ID_NEXT, w - 28.0, '\u{E76C}')] {
            if ui.hit(id, x, y, 26.0, 26.0) {
                ui.fill(x, y, 26.0, 26.0, 7.0, white(0x1E));
            }
            ui.glyph(x + 13.0, y + 13.0, g, 11.0, white(0xC8));
        }
        y += 32.0;

        // weekday heads
        for (i, d) in heads.iter().enumerate() {
            let cw = ui.text_w(d, 11.0, 600);
            ui.text_mid(i as f32 * CELL + (CELL - cw) / 2.0, y + 8.0, d, 11.0, 600, white(0x70), 0.0);
        }
        y += 20.0;

        // the grid: always 6 rows so the panel never changes height while stepping months
        let first = weekday(self.year, self.month, 1);
        let n = days_in(self.year, self.month);
        let (py, pm) = if self.month == 1 { (self.year - 1, 12) } else { (self.year, self.month - 1) };
        let prev_n = days_in(py, pm);
        let rh = if chinese { 42.0 } else { CELL - 4.0 };
        let mut extra = 0;
        for cell in 0..42 {
            let col = cell % 7;
            let d = cell - first + 1;
            let (num, inside) = if d < 1 {
                (prev_n + d, false)
            } else if d > n {
                (d - n, false)
            } else {
                (d, true)
            };
            let cx = col as f32 * CELL + CELL / 2.0;
            let cy = y + if chinese { 13.0 } else { rh / 2.0 };
            let is_today = inside && (self.year, self.month, d) == (ty, tm, td);
            let info = if inside { chinese::day(crate::i18n::lang(), self.year, self.month, d) } else { None };
            let schedule = info.as_ref().and_then(|day| day.schedule);
            if let Some(day) = info.as_ref().filter(|day| matches!(day.schedule, Some(("休", _)))) {
                let height = rh + day.events.len().saturating_sub(1) as f32 * 13.0;
                let tint = (255, 130, 117, 44);
                ui.fill(col as f32 * CELL + 1.0, y + 1.0, CELL - 2.0, height - 2.0, 5.0, tint);
            }
            if is_today {
                ui.circle(cx, cy, if chinese { 10.5 } else { 13.0 }, ACCENT4);
            } else if self.festive && inside && self.month == 12 && d == 25 {
                ui.circle(cx, cy, if chinese { 10.5 } else { 13.0 }, XMAS_RED);
            }
            let s = num.to_string();
            let c = if is_today || (self.festive && inside && self.month == 12 && d == 25) {
                (255, 255, 255, 255)
            } else if !inside {
                white(0x48)
            } else if schedule.is_none() && (col == 0 || col == 6) {
                white(0x98)
            } else {
                white(0xE6)
            };
            let sw = ui.text_w(&s, 12.5, if is_today { 600 } else { 400 });
            ui.text_mid(cx - sw / 2.0, cy, &s, 12.5, if is_today { 600 } else { 400 }, c, 0.0);
            if let Some(info) = info {
                if let Some((mark, color)) = schedule {
                    ui.text_mid(cx + 7., cy - 6., mark, 9., 700, color.ink(), 10.);
                }
                if info.events.is_empty() {
                    let width = ui.text_w(&info.short, 10., 400);
                    ui.text_mid(cx-width/2., cy+18., &info.short, 10., 400, white(0xB0), CELL);
                }
                for (i,(name,color)) in info.events.iter().enumerate() {
                    let width = ui.text_w(name, 10., 600);
                    ui.text_mid(cx-width/2., cy+18.+i as f32*13., name, 10., 600, color.ink(), CELL);
                    extra = extra.max(i);
                }
            }
            if col == 6 { y += rh + extra as f32*13.; extra = 0; }
        }
        y += 6.0;

        ui.divider(y);
        y += 6.0;
        for (id, label) in [(ID_NOTIF, "Notifications"), (ID_SETTINGS, "Date & Time Settings…")] {
            ui.row(id, 0.0, y, w, 28.0);
            ui.text_mid(8.0, y + 14.0, crate::i18n::t(label), 13.0, 400, white(0xE6), w - 16.0);
            y += 28.0;
        }
        y
    }

    fn click(&mut self, id: u32, _fx: f32) -> Cmd {
        match id {
            ID_PREV => self.step(-1),
            ID_NEXT => self.step(1),
            ID_TITLE => (self.year, self.month) = { let (y, m, _) = today(); (y, m) },
            ID_NOTIF => return Cmd::Launch("ms-actioncenter:".into()),
            ID_SETTINGS => return Cmd::Launch("ms-settings:dateandtime".into()),
            _ => {}
        }
        Cmd::None
    }

    fn wheel(&mut self, delta: i32) {
        self.step(if delta > 0 { -1 } else { 1 });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::Lang;

    #[test]
    #[ignore = "renders in an isolated process with Chinese language"]
    fn october_holiday_tiles() {
        crate::i18n::set("zh-CN");
        let (w, h, pixels) = crate::flyout::snapshot(&mut CalFly { year: 2026, month: 10, festive: false }, 2.0);
        let tint = [48, 47, 69, 255]; // BGRA holiday highlight blended over the snapshot panel.
        let mut spans = Vec::new();
        for row in pixels.chunks_exact(w as usize * 4) {
            let runs = row.chunks_exact(4).collect::<Vec<_>>();
            let tiles = runs.split(|pixel| *pixel != tint).filter(|run| run.len() > 48).count();
            if tiles > 0 && spans.last() != Some(&tiles) { spans.push(tiles); }
        }
        assert!(spans.contains(&3) && spans.contains(&4), "missing holiday rows: {spans:?}");
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/target/calendar-holidays.png");
        assert!(crate::gfx::save_png(path, w, h, &pixels));
    }

    #[test]
    fn holiday_schedule_is_independent_of_festivals_and_terms() {
        let get = |y,m,d| chinese::day(Lang::ZhCn, y,m,d).unwrap();
        for (y,m,d,mark) in [(2026,10,1,"休"),(2026,10,10,"班"),(2027,1,31,"班"),(2027,2,13,"休"),(2027,2,14,"班")] {
            assert_eq!(get(y,m,d).schedule.unwrap().0, mark);
        }
        assert!(get(2026,11,28).schedule.is_none());
        assert!(get(2030,10,1).schedule.is_none());
        assert!(get(2026,11,7).events.iter().any(|(s,_)| s=="立冬"));
        assert!(get(2026,2,16).events.iter().any(|(s,_)| s=="除夕"));
        let overlap=get(2020,10,1);
        for name in ["国庆节","中秋节"] { assert!(overlap.events.iter().any(|(s,_)|s==name)); }
    }

    #[test]
    fn chinese_lunar_label_follows_the_local_date_and_interface_language() {
        for (y, m, d, expected) in [
            (2026, 2, 17, "农历正月初一"),
            (2025, 7, 25, "农历闰六月初一"),
            (2026, 11, 28, "农历十月二十"),
        ] {
            assert_eq!(chinese::day(Lang::ZhCn, y, m, d).unwrap().lunar, expected);
        }
        for lang in [Lang::En, Lang::Id] {
            assert!(chinese::day(lang, 2026, 11, 28).is_none());
        }
    }

    #[test]
    fn christmas_countdown() {
        assert_eq!(days_to_christmas(2026, 11, 30), 25);
        assert_eq!(days_to_christmas(2026, 12, 1), 24);
        assert_eq!(days_to_christmas(2026, 12, 25), 0);
        assert_eq!(days_to_christmas(2026, 12, 26), 364);
        assert_eq!(days_to_christmas(2027, 12, 31), 360); // into 2028, a leap year
    }
}
