//! 解析后的计划与 occurrence 推进。
//!
//! 日与星期同时受限时取 AND：crontab 的 5 字段取 OR，这种组合在进入本模块前已被拒绝。

use super::fields::{
    months, weekdays, Field, DAY_MAX, DAY_MIN, HOUR_MAX, HOUR_MIN, MINUTE_MAX, MINUTE_MIN,
    MONTH_MAX, MONTH_MIN, SECOND_MAX, SECOND_MIN, WEEKDAY_MAX, WEEKDAY_MIN, YEAR_MAX, YEAR_MIN,
};
use super::Error;
use jiff::civil::{Date, DateTime, Time};

/// 向前搜索的上限：超过它视为没有可用的 occurrence，避免永不匹配的表达式空转。
const SEARCH_LIMIT_YEARS: i16 = 400;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Schedule {
    seconds: Field,
    minutes: Field,
    hours: Field,
    days: Field,
    months: Field,
    weekdays: Field,
    years: Option<Field>,
}

impl Schedule {
    /// 只收 7 字段：5 字段先经 crontab 换算、6 字段先补年份 `*`，进入引擎前都已是这一形式。
    pub(crate) fn parse(expression: &str) -> Result<Self, Error> {
        let parts = expression.split_whitespace().collect::<Vec<_>>();
        let [second, minute, hour, day, month, weekday, year] = parts[..] else {
            return Err(Error::Fields(parts.len()));
        };
        Ok(Self {
            seconds: Field::parse(second, SECOND_MIN, SECOND_MAX, &[])?,
            minutes: Field::parse(minute, MINUTE_MIN, MINUTE_MAX, &[])?,
            hours: Field::parse(hour, HOUR_MIN, HOUR_MAX, &[])?,
            days: Field::parse(day, DAY_MIN, DAY_MAX, &[])?,
            months: Field::parse(month, MONTH_MIN, MONTH_MAX, months())?,
            weekdays: Field::parse(weekday, WEEKDAY_MIN, WEEKDAY_MAX, weekdays())?,
            years: match year {
                "*" | "?" => None,
                text => Some(Field::parse(text, YEAR_MIN, YEAR_MAX, &[])?),
            },
        })
    }

    /// 严格晚于 `after` 的第一个 occurrence，按墙钟解释。
    pub(crate) fn next_after(&self, after: DateTime) -> Option<DateTime> {
        let (first_month, first_hour, first_minute, first_second) = (
            self.months.first()?,
            self.hours.first()?,
            self.minutes.first()?,
            self.seconds.first()?,
        );
        if !self.has_possible_month_day() || self.weekdays.first().is_none() {
            return None;
        }
        let limit = after.year().saturating_add(SEARCH_LIMIT_YEARS);
        let mut date = after.date();
        let (mut hour, mut minute, mut second) = (
            u32::try_from(after.hour()).ok()?,
            u32::try_from(after.minute()).ok()?,
            u32::try_from(after.second()).ok()? + 1,
        );
        if second > 59 {
            second = 0;
            minute += 1;
        }
        if minute > 59 {
            minute = 0;
            hour += 1;
        }
        if hour > 23 {
            hour = 0;
            date = date.tomorrow().ok()?;
        }
        let (mut year, mut month, mut day) = (
            date.year(),
            u32::from(date.month().unsigned_abs()),
            u32::from(date.day().unsigned_abs()),
        );
        loop {
            if year > limit {
                return None;
            }
            if let Some(years) = &self.years {
                let next_y =
                    i16::try_from(years.next_at_or_after(u32::try_from(year).unwrap_or(0))?)
                        .ok()?;
                if next_y > limit {
                    return None;
                }
                if next_y != year {
                    (year, month, day) = (next_y, first_month, 1);
                    (hour, minute, second) = (first_hour, first_minute, first_second);
                }
            }
            match self.months.next_at_or_after(month) {
                Some(next_m) if next_m == month => {}
                Some(next_m) => {
                    (month, day) = (next_m, 1);
                    (hour, minute, second) = (first_hour, first_minute, first_second);
                }
                None => {
                    (year, month, day) = (year.checked_add(1)?, first_month, 1);
                    (hour, minute, second) = (first_hour, first_minute, first_second);
                    continue;
                }
            }
            let max_day = Date::new(year, month as i8, 1).ok()?.days_in_month() as u32;
            let Some(matched) = self.next_matching_day(year, month, day, max_day) else {
                (month, day) = (month + 1, 1);
                (hour, minute, second) = (first_hour, first_minute, first_second);
                continue;
            };
            let matched_day = u32::from(matched.day().unsigned_abs());
            if matched_day != day {
                day = matched_day;
                (hour, minute, second) = (first_hour, first_minute, first_second);
            }
            match self.hours.next_at_or_after(hour) {
                Some(h) if h == hour => {}
                Some(h) => return build(matched, h, first_minute, first_second),
                None => {
                    day += 1;
                    (hour, minute, second) = (first_hour, first_minute, first_second);
                    continue;
                }
            }
            match self.minutes.next_at_or_after(minute) {
                Some(m) if m == minute => {}
                Some(m) => return build(matched, hour, m, first_second),
                None => {
                    hour += 1;
                    (minute, second) = (first_minute, first_second);
                    continue;
                }
            }
            match self.seconds.next_at_or_after(second) {
                Some(s) => return build(matched, hour, minute, s),
                None => {
                    minute += 1;
                    second = first_second;
                }
            }
        }
    }

    /// 不晚于 `at` 的最后一个 occurrence，按墙钟解释。
    pub(crate) fn previous_at_or_before(&self, at: DateTime) -> Option<DateTime> {
        let (last_month, last_hour, last_minute, last_second) = (
            self.months.last()?,
            self.hours.last()?,
            self.minutes.last()?,
            self.seconds.last()?,
        );
        if !self.has_possible_month_day() || self.weekdays.first().is_none() {
            return None;
        }
        let floor = at.year().saturating_sub(SEARCH_LIMIT_YEARS);
        let (mut year, mut month, mut day) = (
            at.year(),
            u32::from(at.month().unsigned_abs()),
            u32::from(at.day().unsigned_abs()),
        );
        let (mut hour, mut minute, mut second) = (
            u32::try_from(at.hour()).ok()?,
            u32::try_from(at.minute()).ok()?,
            u32::try_from(at.second()).ok()?,
        );
        loop {
            if year < floor {
                return None;
            }
            if let Some(years) = &self.years {
                let prev_y =
                    i16::try_from(years.prev_at_or_before(u32::try_from(year).ok()?)?).ok()?;
                if prev_y < floor {
                    return None;
                }
                if prev_y != year {
                    (year, month, day) = (prev_y, last_month, 31);
                    (hour, minute, second) = (last_hour, last_minute, last_second);
                }
            }
            match self.months.prev_at_or_before(month) {
                Some(prev_m) if prev_m == month => {}
                Some(prev_m) => {
                    (month, day) = (prev_m, 31);
                    (hour, minute, second) = (last_hour, last_minute, last_second);
                }
                None => {
                    (year, month, day) = (year.checked_sub(1)?, last_month, 31);
                    (hour, minute, second) = (last_hour, last_minute, last_second);
                    continue;
                }
            }
            let max_day = Date::new(year, month as i8, 1).ok()?.days_in_month() as u32;
            if day > max_day {
                day = max_day;
                (hour, minute, second) = (last_hour, last_minute, last_second);
            }
            let Some(matched) = self.prev_matching_day(year, month, day) else {
                step_prev_month(&mut year, &mut month, last_month)?;
                day = 31;
                (hour, minute, second) = (last_hour, last_minute, last_second);
                continue;
            };
            let matched_day = u32::from(matched.day().unsigned_abs());
            if matched_day != day {
                day = matched_day;
                (hour, minute, second) = (last_hour, last_minute, last_second);
            }
            match self.hours.prev_at_or_before(hour) {
                Some(h) if h == hour => {}
                Some(h) => return build(matched, h, last_minute, last_second),
                None => {
                    step_prev_day(&mut year, &mut month, &mut day, last_month)?;
                    (hour, minute, second) = (last_hour, last_minute, last_second);
                    continue;
                }
            }
            match self.minutes.prev_at_or_before(minute) {
                Some(m) if m == minute => {}
                Some(m) => return build(matched, hour, m, last_second),
                None => {
                    if hour == 0 {
                        step_prev_day(&mut year, &mut month, &mut day, last_month)?;
                        (hour, minute, second) = (last_hour, last_minute, last_second);
                    } else {
                        hour -= 1;
                        (minute, second) = (last_minute, last_second);
                    }
                    continue;
                }
            }
            match self.seconds.prev_at_or_before(second) {
                Some(s) => return build(matched, hour, minute, s),
                None => {
                    if minute == 0 {
                        if hour == 0 {
                            step_prev_day(&mut year, &mut month, &mut day, last_month)?;
                            (hour, minute, second) = (last_hour, last_minute, last_second);
                        } else {
                            hour -= 1;
                            (minute, second) = (last_minute, last_second);
                        }
                    } else {
                        minute -= 1;
                        second = last_second;
                    }
                }
            }
        }
    }

    /// 触发集合相同即视为同一计划：`*/2` 与 `1,3,5,7` 写法不同但触发时刻相同。
    pub(crate) fn same_occurrences(&self, other: &Self) -> bool {
        self.seconds == other.seconds
            && self.minutes == other.minutes
            && self.hours == other.hours
            && self.days == other.days
            && self.months == other.months
            && self.weekdays == other.weekdays
            && self.years == other.years
    }

    fn has_possible_month_day(&self) -> bool {
        let Some(first_day) = self.days.first() else {
            return false;
        };
        (MONTH_MIN..=MONTH_MAX).any(|m| self.months.matches(m) && first_day <= max_month_days(m))
    }

    fn next_matching_day(&self, year: i16, month: u32, start: u32, max_day: u32) -> Option<Date> {
        let mut probe = start;
        while let Some(d) = self.days.next_at_or_after(probe) {
            if d > max_day {
                return None;
            }
            let cand = Date::new(year, month as i8, d as i8).ok()?;
            if self.weekdays.matches(weekday_number(cand)) {
                return Some(cand);
            }
            probe = d + 1;
        }
        None
    }

    fn prev_matching_day(&self, year: i16, month: u32, start: u32) -> Option<Date> {
        let mut probe = start;
        while let Some(d) = self.days.prev_at_or_before(probe) {
            let cand = Date::new(year, month as i8, d as i8).ok()?;
            if self.weekdays.matches(weekday_number(cand)) {
                return Some(cand);
            }
            if d == 1 {
                return None;
            }
            probe = d - 1;
        }
        None
    }
}

fn max_month_days(month: u32) -> u32 {
    match month {
        2 => 29,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

fn step_prev_month(year: &mut i16, month: &mut u32, last_month: u32) -> Option<()> {
    if *month == 1 {
        *year = year.checked_sub(1)?;
        *month = last_month;
    } else {
        *month -= 1;
    }
    Some(())
}

fn step_prev_day(year: &mut i16, month: &mut u32, day: &mut u32, last_month: u32) -> Option<()> {
    if *day == 1 {
        step_prev_month(year, month, last_month)?;
        *day = 31;
    } else {
        *day -= 1;
    }
    Some(())
}

/// 引擎编号：1 是周日，7 是周六。
fn weekday_number(date: Date) -> u32 {
    let offset = u32::try_from(date.weekday().to_monday_zero_offset()).unwrap_or_default();
    (offset + 1) % 7 + 1
}

fn build(date: Date, hour: u32, minute: u32, second: u32) -> Option<DateTime> {
    let hour = i8::try_from(hour).ok()?;
    let minute = i8::try_from(minute).ok()?;
    let second = i8::try_from(second).ok()?;
    let time = Time::new(hour, minute, second, 0).ok()?;
    Some(DateTime::from_parts(date, time))
}
