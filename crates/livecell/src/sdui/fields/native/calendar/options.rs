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

/// 月面板格子里的缩写月名，标题与日期文字仍用全称。
pub(super) const SHORT_MONTHS: [&str; 12] = [
    "sdui-month-short-january",
    "sdui-month-short-february",
    "sdui-month-short-march",
    "sdui-month-short-april",
    "sdui-month-short-may",
    "sdui-month-short-june",
    "sdui-month-short-july",
    "sdui-month-short-august",
    "sdui-month-short-september",
    "sdui-month-short-october",
    "sdui-month-short-november",
    "sdui-month-short-december",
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
    /// 没写时只有纯日期在选完后关闭，带时间的还要接着选时间。
    pub(in crate::sdui::fields::native) close_on_date_selection: Option<Closure<bool>>,
    pub(in crate::sdui::fields::native) default_focused_date: Option<Closure<String>>,
    pub(in crate::sdui::fields::native) month_labels: Option<Closure<Vec<String>>>,
    pub(in crate::sdui::fields::native) weekday_labels: Closure<Vec<String>>,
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
            close_on_date_selection: None,
            default_focused_date: None,
            month_labels: None,
            weekday_labels: names(&WEEKDAYS),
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

    /// 应用写的月份名；没写时为空，由 `labels` 取内置文案。
    pub(super) fn authored_months(&self, ctx: &ClosureCtx<'_>) -> Vec<String> {
        self.month_labels
            .as_ref()
            .map(|closure| closure.get(ctx))
            .unwrap_or_default()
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
