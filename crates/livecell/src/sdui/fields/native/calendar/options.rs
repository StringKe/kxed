//! 月历的声明选项与内置月份、星期文案。

use crate::sdui::schema::{Closure, ClosureCtx};

pub(super) const WEEKDAYS: [&str; 7] = [
    "sdui-weekday-sun",
    "sdui-weekday-mon",
    "sdui-weekday-tue",
    "sdui-weekday-wed",
    "sdui-weekday-thu",
    "sdui-weekday-fri",
    "sdui-weekday-sat",
];

pub(super) const MONTHS: [&str; 12] = [
    "sdui-month-january",
    "sdui-month-february",
    "sdui-month-march",
    "sdui-month-april",
    "sdui-month-may",
    "sdui-month-june",
    "sdui-month-july",
    "sdui-month-august",
    "sdui-month-september",
    "sdui-month-october",
    "sdui-month-november",
    "sdui-month-december",
];

fn text(key: &'static str) -> Closure<String> {
    crate::sdui::i18n::msg(key)
}

fn names(keys: &'static [&'static str]) -> Closure<Vec<String>> {
    Closure::new(move |ctx| keys.iter().map(|key| ctx.sdui(key)).collect())
}

pub(in crate::sdui::fields::native) struct CalendarOptions {
    pub(in crate::sdui::fields::native) first_day_of_week: Closure<u8>,
    pub(in crate::sdui::fields::native) disabled_dates: Closure<Vec<String>>,
    pub(in crate::sdui::fields::native) close_on_date_selection: Closure<bool>,
    pub(in crate::sdui::fields::native) default_focused_date: Option<Closure<String>>,
    pub(in crate::sdui::fields::native) month_labels: Closure<Vec<String>>,
    pub(in crate::sdui::fields::native) weekday_labels: Closure<Vec<String>>,
    pub(in crate::sdui::fields::native) open_label: Closure<String>,
    pub(in crate::sdui::fields::native) previous_label: Closure<String>,
    pub(in crate::sdui::fields::native) next_label: Closure<String>,
    pub(in crate::sdui::fields::native) month_view_label: Closure<String>,
    pub(in crate::sdui::fields::native) year_view_label: Closure<String>,
    pub(in crate::sdui::fields::native) previous_year_label: Closure<String>,
    pub(in crate::sdui::fields::native) next_year_label: Closure<String>,
    pub(in crate::sdui::fields::native) previous_decade_label: Closure<String>,
    pub(in crate::sdui::fields::native) next_decade_label: Closure<String>,
}

impl CalendarOptions {
    pub(in crate::sdui::fields::native) fn new() -> Self {
        Self {
            first_day_of_week: Closure::value(1),
            disabled_dates: Closure::value(Vec::new()),
            close_on_date_selection: Closure::value(false),
            default_focused_date: None,
            month_labels: names(&MONTHS),
            weekday_labels: names(&WEEKDAYS),
            open_label: text("sdui-calendar-open"),
            previous_label: text("sdui-calendar-previous-month"),
            next_label: text("sdui-calendar-next-month"),
            month_view_label: text("sdui-calendar-choose-month"),
            year_view_label: text("sdui-calendar-choose-year"),
            previous_year_label: text("sdui-calendar-previous-year"),
            next_year_label: text("sdui-calendar-next-year"),
            previous_decade_label: text("sdui-calendar-previous-decade"),
            next_decade_label: text("sdui-calendar-next-decade"),
        }
    }
}

pub(super) fn labels(
    authored: Vec<String>,
    fallback: &[&str],
    ctx: &ClosureCtx<'_>,
) -> Vec<String> {
    if authored.len() == fallback.len() {
        authored
    } else {
        fallback.iter().map(|key| ctx.sdui(key)).collect()
    }
}
