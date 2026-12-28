use crate::i18n::Lang;
use std::{cell::RefCell, collections::BTreeMap, rc::Rc};
use tyme4rs::tyme::{solar::SolarDay, Culture};

#[derive(Clone, Copy)]
pub(crate) enum Accent {
    Term,
    Festival,
    Work,
}

impl Accent {
    pub(crate) fn rgb(self) -> (u8, u8, u8) {
        match self {
            Self::Term => (110, 217, 188),
            Self::Festival => (255, 159, 139),
            Self::Work => (167, 190, 219),
        }
    }
    pub(super) fn ink(self) -> (u8, u8, u8, u8) {
        let (r, g, b) = self.rgb();
        (r, g, b, 255)
    }
}

pub(crate) struct Day {
    pub(crate) lunar: String,
    pub(super) short: String,
    pub(crate) events: Vec<(String, Accent)>,
    pub(crate) schedule: Option<(&'static str, Accent)>,
}

type Date = (i32, i32, i32);
thread_local! { static DAYS: RefCell<BTreeMap<Date, Rc<Day>>> = RefCell::default(); }

pub(crate) fn day(lang: Lang, year: i32, month: i32, day: i32) -> Option<Rc<Day>> {
    if lang != Lang::ZhCn || !(1901..=2101).contains(&year) {
        return None;
    }
    let key = (year, month, day);
    DAYS.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some(v) = cache.get(&key) {
            return Some(v.clone());
        }
        let date =
            SolarDay::new(year as isize, month.try_into().ok()?, day.try_into().ok()?).ok()?;
        let lunar = date.get_lunar_day();
        let month_name = lunar
            .get_lunar_month()
            .get_name()
            .replace("十一月", "冬月")
            .replace("十二月", "腊月");
        let day_name = lunar.get_name();
        let mut events = Vec::new();
        let term = date.get_term_day();
        if term.get_day_index() == 0 {
            events.push((term.get_name(), Accent::Term));
        }
        if let Some(f) = lunar.get_festival() {
            events.push((f.get_name(), Accent::Festival));
        }
        if let Some(f) = date.get_festival() {
            events.push((f.get_name(), Accent::Festival));
        }
        // Published mainland holiday arrangements, including weekend make-up workdays.
        let schedule = date.get_legal_holiday().map(|h| {
            if h.is_work() {
                ("班", Accent::Work)
            } else {
                ("休", Accent::Festival)
            }
        });
        let info = Rc::new(Day {
            lunar: format!("农历{month_name}{day_name}"),
            short: if lunar.get_day() == 1 {
                month_name
            } else {
                day_name
            },
            events,
            schedule,
        });
        if cache.len() >= 96 {
            cache.clear();
        }
        cache.insert(key, info.clone());
        Some(info)
    })
}
