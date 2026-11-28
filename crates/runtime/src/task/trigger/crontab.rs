use crate::task::TriggerError;
use std::collections::BTreeSet;

const SUNDAY_ALIAS: u32 = 7;

/// 6、7 字段星期的数字编号：调用方写的表达式只收名称，本 crate 写下的规范化与持久形式按引擎编号读回。
#[derive(Clone, Copy)]
pub(super) enum Weekdays {
    Named,
    Engine,
}

impl Weekdays {
    pub(super) fn check(self, day_of_week: &str) -> Result<(), TriggerError> {
        let numeric = day_of_week.split(',').any(|item| {
            let base = item.split('/').next().unwrap_or(item);
            base.bytes().any(|byte| byte.is_ascii_digit())
        });
        match self {
            Self::Named if numeric => Err(TriggerError::CronSyntax(format!(
                "6- and 7-field Cron day-of-week `{day_of_week}` must use names SUN-SAT: crontab reads 1 as Monday while 6- and 7-field cron reads 1 as Sunday; write names such as `MON-FRI`, use the 5-field form where 1 is Monday, or `CronSchedule::parse_normalized` for strings returned by `normalized()`"
            ))),
            _ => Ok(()),
        }
    }
}

/// 5 字段按标准 crontab 解释（星期 0-7，0 与 7 为周日），数字星期换算为引擎 1-7 编号；同时限制日与周因 OR/AND 语义冲突直接拒绝。
pub(super) fn normalize(fields: [&str; 5]) -> Result<String, TriggerError> {
    let [minute, hour, day_of_month, month, day_of_week] = fields;
    if restricted(day_of_month) && restricted(day_of_week) {
        return Err(TriggerError::CronSyntax(format!(
            "5-field Cron cannot restrict both day-of-month `{day_of_month}` and day-of-week `{day_of_week}`: crontab matches either field while this engine requires both; use `*` in one of them or schedule each condition separately"
        )));
    }
    let day_of_week = day_of_week
        .split(',')
        .map(day_of_week_item)
        .collect::<Result<Vec<_>, _>>()?
        .join(",");
    Ok(format!(
        "0 {minute} {hour} {day_of_month} {month} {day_of_week} *"
    ))
}

// crontab 以首字符 `*` 判定字段未受限，`*/2` 也按未受限处理，此时两边语义同为 AND。
fn restricted(field: &str) -> bool {
    !field.starts_with(['*', '?'])
}

fn day_of_week_item(item: &str) -> Result<String, TriggerError> {
    if item == "*" || item == "?" || item.bytes().any(|byte| byte.is_ascii_alphabetic()) {
        return Ok(item.to_owned());
    }
    let (base, step) = match item.split_once('/') {
        Some((base, step)) => (base, Some(number(step, item)?)),
        None => (item, None),
    };
    let (start, end) = match base.split_once('-') {
        _ if base == "*" => (0, SUNDAY_ALIAS),
        Some((start, end)) => (weekday(start, item)?, weekday(end, item)?),
        None => {
            let point = weekday(base, item)?;
            (point, if step.is_some() { SUNDAY_ALIAS } else { point })
        }
    };
    let step = step.unwrap_or(1);
    if start > end || step == 0 {
        return Err(invalid(item));
    }
    let days = (start..=end)
        .step_by(step as usize)
        .map(|day| day % 7 + 1)
        .collect::<BTreeSet<_>>();
    Ok(days
        .iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join(","))
}

fn weekday(text: &str, item: &str) -> Result<u32, TriggerError> {
    number(text, item).and_then(|day| {
        if day <= SUNDAY_ALIAS {
            Ok(day)
        } else {
            Err(invalid(item))
        }
    })
}

fn number(text: &str, item: &str) -> Result<u32, TriggerError> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(invalid(item));
    }
    text.parse().map_err(|_| invalid(item))
}

fn invalid(item: &str) -> TriggerError {
    TriggerError::CronSyntax(format!(
        "invalid day-of-week `{item}`: 5-field Cron accepts 0-7 (0 and 7 are Sunday, 1 is Monday), SUN-SAT, ranges and steps"
    ))
}

#[cfg(test)]
mod tests {
    use crate::task::{CronSchedule, TriggerError};
    use jiff::civil::Weekday;
    use jiff::tz::TimeZone;
    use jiff::Timestamp;
    use std::str::FromStr;

    fn next(expression: &str, count: usize) -> Vec<Timestamp> {
        let start = Timestamp::from_str("2026-09-26T12:00:00Z").expect("a fixed instant");
        CronSchedule::parse(expression)
            .unwrap()
            .compiled()
            .after(&start)
            .take(count)
            .collect()
    }

    fn weekdays(expression: &str, count: usize) -> Vec<Weekday> {
        next(expression, count)
            .iter()
            .map(|at| at.to_zoned_datetime(TimeZone::UTC).weekday())
            .collect()
    }

    #[test]
    fn crontab_weekdays_one_to_five_fire_monday_through_friday() {
        let fires = next("0 9 * * 1-5", 6);
        assert!(fires.iter().all(|fire| {
            let zoned = fire.to_zoned_datetime(TimeZone::UTC);
            zoned.hour() == 9 && zoned.minute() == 0
        }));
        assert_eq!(
            weekdays("0 9 * * 1-5", 6),
            [
                Weekday::Monday,
                Weekday::Tuesday,
                Weekday::Wednesday,
                Weekday::Thursday,
                Weekday::Friday,
                Weekday::Monday
            ]
        );
    }

    #[test]
    fn crontab_sunday_accepts_zero_and_seven() {
        assert_eq!(weekdays("0 0 * * 0", 2), [Weekday::Sunday, Weekday::Sunday]);
        assert_eq!(weekdays("0 0 * * 7", 2), [Weekday::Sunday, Weekday::Sunday]);
        assert_eq!(
            weekdays("0 0 * * 5-7", 3),
            [Weekday::Sunday, Weekday::Friday, Weekday::Saturday]
        );
        assert_eq!(
            weekdays("0 0 * * SUN,1-5/2", 4),
            [
                Weekday::Sunday,
                Weekday::Monday,
                Weekday::Wednesday,
                Weekday::Friday
            ]
        );
    }

    #[test]
    fn crontab_rejects_restricting_both_day_fields_and_invalid_weekdays() {
        for expression in ["0 0 1,15 * 1", "0 0 1 * MON", "0 0 * * 8", "0 0 * * 5-1"] {
            assert!(
                matches!(
                    CronSchedule::parse(expression),
                    Err(TriggerError::CronSyntax(_))
                ),
                "{expression}"
            );
        }
        assert_eq!(weekdays("0 0 */2 * 1", 1).len(), 1);
    }

    #[test]
    fn six_and_seven_field_numeric_weekdays_are_rejected() {
        for expression in [
            "0 0 9 * * 1-5",
            "0 0 9 * * 1-5 *",
            "0 0 9 * * MON,2 *",
            "0 0 9 * * 1/2",
            "CRON_TZ=Asia/Shanghai 0 0 9 * * 1",
        ] {
            assert!(
                matches!(
                    CronSchedule::parse(expression),
                    Err(TriggerError::CronSyntax(_))
                ),
                "{expression}"
            );
        }
        for expression in ["0 0 9 * * */2", "0 0 9 * * ? *", "0 0 9 1 * *"] {
            CronSchedule::parse(expression).unwrap();
        }
    }

    #[test]
    fn weekday_names_and_crontab_numbers_fire_monday_through_friday_in_every_form() {
        let monday_to_friday = [
            Weekday::Monday,
            Weekday::Tuesday,
            Weekday::Wednesday,
            Weekday::Thursday,
            Weekday::Friday,
            Weekday::Monday,
        ];
        for expression in [
            "0 9 * * 1-5",
            "0 9 * * MON-FRI",
            "0 0 9 * * MON-FRI",
            "0 0 9 * * MON-FRI *",
        ] {
            assert_eq!(weekdays(expression, 6), monday_to_friday, "{expression}");
        }
    }

    #[test]
    fn normalized_forms_parse_back_with_engine_numbering() {
        let crontab = CronSchedule::parse("0 9 * * 1-5").unwrap();
        assert!(matches!(
            CronSchedule::parse(crontab.normalized()),
            Err(TriggerError::CronSyntax(_))
        ));
        let reloaded = CronSchedule::parse_normalized(crontab.normalized()).unwrap();
        assert!(reloaded.same_occurrences(&crontab));
        assert_eq!(reloaded.normalized(), crontab.normalized());
        assert!(matches!(
            CronSchedule::parse_normalized("0 9 * * 1-5"),
            Err(TriggerError::CronSyntax(_))
        ));
        let engine = CronSchedule::parse_normalized("0 0 9 * * 1-5 *").unwrap();
        let start = Timestamp::from_str("2026-09-26T12:00:00Z").expect("a fixed instant");
        let fired = engine
            .compiled()
            .after(&start)
            .take(5)
            .map(|fire| fire.to_zoned_datetime(TimeZone::UTC).weekday())
            .collect::<Vec<_>>();
        assert_eq!(
            fired,
            [
                Weekday::Sunday,
                Weekday::Monday,
                Weekday::Tuesday,
                Weekday::Wednesday,
                Weekday::Thursday
            ]
        );
        let stored = CronSchedule::parse_stored("0 0 9 * * 1-5 *").unwrap();
        assert!(stored.same_occurrences(&engine));
    }

    #[test]
    fn expressions_whose_normalized_form_exceeds_the_limit_are_rejected() {
        let six_fields = |seconds: usize| format!("{} 0 0 1 1 *", vec!["0"; seconds].join(","));
        let longest = six_fields(507);
        assert_eq!(longest.len(), 1023);
        assert!(matches!(
            CronSchedule::parse(longest),
            Err(TriggerError::CronTooLong {
                bytes: 1025,
                limit: 1024
            })
        ));
        let accepted = CronSchedule::parse(six_fields(506)).unwrap();
        assert_eq!(
            CronSchedule::parse(accepted.normalized())
                .unwrap()
                .normalized(),
            accepted.normalized()
        );
        CronSchedule::parse(accepted.persisted().as_str()).unwrap();
    }
}
