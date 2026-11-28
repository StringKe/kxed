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
        loop {
            if date.year() > limit {
                return None;
            }
            if !self.day_matches(date) {
                date = date.tomorrow().ok()?;
                (hour, minute, second) = (0, 0, 0);
                continue;
            }
            if !self.hours.matches(hour) {
                hour += 1;
                (minute, second) = (0, 0);
                if hour > 23 {
                    hour = 0;
                    date = date.tomorrow().ok()?;
                }
                continue;
            }
            if !self.minutes.matches(minute) {
                minute += 1;
                second = 0;
                if minute > 59 {
                    minute = 0;
                    hour += 1;
                }
                continue;
            }
            if !self.seconds.matches(second) {
                second += 1;
                if second > 59 {
                    second = 0;
                    minute += 1;
                }
                continue;
            }
            return build(date, hour, minute, second);
        }
    }

    /// 不晚于 `at` 的最后一个 occurrence，按墙钟解释。
    pub(crate) fn previous_at_or_before(&self, at: DateTime) -> Option<DateTime> {
        let floor = at.year().saturating_sub(SEARCH_LIMIT_YEARS);
        let mut date = at.date();
        let (mut hour, mut minute, mut second) = (
            u32::try_from(at.hour()).ok()?,
            u32::try_from(at.minute()).ok()?,
            u32::try_from(at.second()).ok()?,
        );
        loop {
            if date.year() < floor {
                return None;
            }
            if !self.day_matches(date) {
                date = date.yesterday().ok()?;
                (hour, minute, second) = (23, 59, 59);
                continue;
            }
            if !self.hours.matches(hour) {
                if hour == 0 {
                    date = date.yesterday().ok()?;
                    (hour, minute, second) = (23, 59, 59);
                } else {
                    hour -= 1;
                    (minute, second) = (59, 59);
                }
                continue;
            }
            if !self.minutes.matches(minute) {
                if minute == 0 {
                    if hour == 0 {
                        date = date.yesterday().ok()?;
                        (hour, minute, second) = (23, 59, 59);
                    } else {
                        hour -= 1;
                        (minute, second) = (59, 59);
                    }
                } else {
                    minute -= 1;
                    second = 59;
                }
                continue;
            }
            if !self.seconds.matches(second) {
                if second == 0 {
                    if minute == 0 {
                        if hour == 0 {
                            date = date.yesterday().ok()?;
                            (hour, minute, second) = (23, 59, 59);
                        } else {
                            hour -= 1;
                            (minute, second) = (59, 59);
                        }
                    } else {
                        minute -= 1;
                        second = 59;
                    }
                } else {
                    second -= 1;
                }
                continue;
            }
            return build(date, hour, minute, second);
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

    /// 日字段与星期字段都受限时须同时满足。
    fn day_matches(&self, date: Date) -> bool {
        self.months.matches(u32::from(date.month().unsigned_abs()))
            && self.days.matches(u32::from(date.day().unsigned_abs()))
            && self.weekdays.matches(weekday_number(date))
            && self
                .years
                .as_ref()
                .is_none_or(|years| years.matches(u32::try_from(date.year()).unwrap_or_default()))
    }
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

#[cfg(test)]
mod tests {
    use super::Schedule;
    use jiff::civil::DateTime;

    fn at(text: &str) -> DateTime {
        use std::str::FromStr;
        DateTime::from_str(text).unwrap()
    }

    fn next(expression: &str, start: &str) -> Vec<String> {
        let schedule = Schedule::parse(expression).unwrap();
        let mut cursor = at(start);
        let mut out = Vec::new();
        for _ in 0..4 {
            let Some(found) = schedule.next_after(cursor) else {
                break;
            };
            out.push(found.to_string());
            cursor = found;
        }
        out
    }

    #[test]
    fn a_seven_field_expression_advances_to_the_next_value() {
        assert_eq!(
            next("0 0 9 * * * *", "2026-09-26T12:00:00")[0],
            "2026-09-27T09:00:00"
        );
    }

    #[test]
    fn an_unrestricted_day_of_week_does_not_narrow_the_day() {
        assert_eq!(
            next("0 0 0 1 1 * *", "2026-06-01T00:00:00"),
            [
                "2027-01-01T00:00:00",
                "2028-01-01T00:00:00",
                "2029-01-01T00:00:00",
                "2030-01-01T00:00:00"
            ]
        );
    }

    #[test]
    fn day_and_weekday_must_both_match() {
        // 2026-09-26 是周六；每月 26 日里最近的一个周一是 2026-10-26。
        let fires = next("0 0 0 26 * MON *", "2026-09-01T00:00:00");
        assert_eq!(fires[0], "2026-10-26T00:00:00");
        // 去掉星期限制后每个月的 26 日都触发，证明前一个用例里星期确实在收窄结果。
        assert_eq!(
            next("0 0 0 26 * * *", "2026-09-01T00:00:00"),
            [
                "2026-09-26T00:00:00",
                "2026-10-26T00:00:00",
                "2026-11-26T00:00:00",
                "2026-12-26T00:00:00"
            ]
        );
    }

    #[test]
    fn stepped_fields_advance_by_the_step() {
        assert_eq!(
            next("0 */15 * * * * *", "2026-09-26T12:07:00"),
            [
                "2026-09-26T12:15:00",
                "2026-09-26T12:30:00",
                "2026-09-26T12:45:00",
                "2026-09-26T13:00:00"
            ]
        );
    }

    #[test]
    fn previous_walks_backwards_to_the_same_values() {
        let schedule = Schedule::parse("0 */15 * * * * *").unwrap();
        let mut cursor = at("2026-09-26T13:00:00");
        let mut back = Vec::new();
        for _ in 0..4 {
            let found = schedule
                .previous_at_or_before(
                    cursor
                        .checked_sub(jiff::SignedDuration::from_secs(1))
                        .unwrap(),
                )
                .unwrap();
            back.push(found.to_string());
            cursor = found;
        }
        assert_eq!(
            back,
            [
                "2026-09-26T12:45:00",
                "2026-09-26T12:30:00",
                "2026-09-26T12:15:00",
                "2026-09-26T12:00:00"
            ]
        );
    }

    #[test]
    fn a_year_field_bounds_the_search() {
        assert_eq!(
            next("0 0 0 1 1 * 2027", "2026-06-01T00:00:00"),
            ["2027-01-01T00:00:00"]
        );
    }

    #[test]
    fn equivalent_spellings_fire_at_the_same_times() {
        let stepped = Schedule::parse("0 */2 * * * * *").unwrap();
        let listed = Schedule::parse("0 0,2,4,6,8,10,12,14,16,18,20,22,24,26,28,30,32,34,36,38,40,42,44,46,48,50,52,54,56,58 * * * * *").unwrap();
        assert!(stepped.same_occurrences(&listed));
        let other = Schedule::parse("0 */3 * * * * *").unwrap();
        assert!(!stepped.same_occurrences(&other));
    }
}
