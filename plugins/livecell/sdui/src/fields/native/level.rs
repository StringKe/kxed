//! 日期字段的取值粒度与月历面板视图。视图与展示位置共用 `{name}:month` 一条 store 路径，
//! 一次 `$field.select` 就同时完成切换视图与定位，因此面板切换不需要浏览器插件。

use super::civil::{days_in_month, CivilDate, CivilMonth};
use serde_json::Value;

const MONTHS_VIEW: &str = "month:";
const YEARS_VIEW: &str = "year:";

/// 日期字段的取值粒度。`Month` 与 `Year` 对应 Mantine 的 MonthPicker 与 YearPicker，
/// 字段值分别是 `YYYY-MM` 与 `YYYY`。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CalendarLevel {
    #[default]
    Day,
    Month,
    Year,
}

impl CalendarLevel {
    pub(super) fn pattern(self) -> &'static str {
        match self {
            Self::Day => r"\d{4}-\d{2}-\d{2}",
            Self::Month => r"\d{4}-\d{2}",
            Self::Year => r"\d{4}",
        }
    }

    pub(super) fn placeholder(self) -> &'static str {
        match self {
            Self::Day => "YYYY-MM-DD",
            Self::Month => "YYYY-MM",
            Self::Year => "YYYY",
        }
    }

    /// 按本粒度解析字段值，落到该期第一天；形状不符时返回 `None`，被篡改的值不会点亮任何格。
    pub(super) fn parse(self, text: &str) -> Option<CivilDate> {
        let trimmed = text.trim();
        match self {
            Self::Day => CivilDate::parse(text),
            Self::Month if trimmed.len() == 7 => CivilMonth::parse(trimmed)?.day(1),
            Self::Year if trimmed.len() == 4 => CivilDate::new(parse_year(trimmed)?, 1, 1),
            Self::Month | Self::Year => None,
        }
    }
}

/// min/max 可以写成任意粒度：`YYYY-MM` 作下界是当月第一天，作上界是当月最后一天。
pub(super) fn parse_bound(text: &str, upper: bool) -> Option<CivilDate> {
    if let Some(date) = CivilDate::parse(text) {
        return Some(date);
    }
    let text = text.trim();
    if text.len() == 7 {
        let month = CivilMonth::parse(text)?;
        return month.day(if upper { month.length() } else { 1 });
    }
    if text.len() != 4 {
        return None;
    }
    let year = parse_year(text)?;
    if upper {
        CivilDate::new(year, 12, days_in_month(year, 12))
    } else {
        CivilDate::new(year, 1, 1)
    }
}

pub(super) fn parse_year(text: &str) -> Option<i32> {
    let year: i32 = text.parse().ok()?;
    (1..=9999).contains(&year).then_some(year)
}

/// 年面板以十年为一页，页首是个位为 0 的年份。
pub(super) fn decade_start(year: i32) -> i32 {
    year - year.rem_euclid(10)
}

/// 月历当前展示的面板：日面板按月、月面板按年、年面板按十年。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PanelView {
    Days(CivilMonth),
    Months(i32),
    Years(i32),
}

impl PanelView {
    /// 月序号与 `YYYY-MM` 是日面板，与既有的 `$field.next` / `$field.prev` 写回值同形。
    pub(super) fn read(value: &Value) -> Option<Self> {
        match value {
            Value::Number(number) => number
                .as_i64()
                .map(|ordinal| Self::Days(CivilMonth::from_ordinal(ordinal))),
            Value::String(text) => {
                if let Some(year) = text.strip_prefix(MONTHS_VIEW) {
                    parse_year(year).map(Self::Months)
                } else if let Some(year) = text.strip_prefix(YEARS_VIEW) {
                    parse_year(year).map(Self::Years)
                } else {
                    CivilMonth::parse(text).map(Self::Days)
                }
            }
            _ => None,
        }
    }

    /// 字段粒度比面板粗时没有更细的面板可去：日面板收成月面板，月面板收成年面板。
    pub(super) fn clamp(self, level: CalendarLevel) -> Self {
        match (level, self) {
            (CalendarLevel::Month, Self::Days(month)) => Self::Months(month.year),
            (CalendarLevel::Year, Self::Days(month)) => Self::Years(month.year),
            (CalendarLevel::Year, Self::Months(year)) => Self::Years(year),
            (_, view) => view,
        }
    }

    pub(super) fn home(level: CalendarLevel, anchor: CivilMonth) -> Self {
        match level {
            CalendarLevel::Day => Self::Days(anchor),
            CalendarLevel::Month => Self::Months(anchor.year),
            CalendarLevel::Year => Self::Years(anchor.year),
        }
    }

    pub(super) fn months_value(year: i32) -> String {
        format!("{MONTHS_VIEW}{year:04}")
    }

    pub(super) fn years_value(year: i32) -> String {
        format!("{YEARS_VIEW}{year:04}")
    }
}
