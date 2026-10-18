use super::zone;
use chrono::{DateTime, Utc};
use cron::Schedule;
use jiff::tz::TimeZone;
use std::time::SystemTime;

/// 内存与持久两条路径都从这里取下一次 occurrence，二者对同一计划算出相同的毫秒，occurrence id 才一致。
pub(crate) struct CompiledCron {
    pub(super) schedule: Schedule,
    pub(super) zone: Option<TimeZone>,
}

impl CompiledCron {
    /// 严格晚于 `after` 的 occurrence，按 UTC 单调递增。
    pub(crate) fn after(&self, after: &DateTime<Utc>) -> impl Iterator<Item = DateTime<Utc>> + '_ {
        let after = *after;
        let start = match &self.zone {
            None => Some(after),
            Some(zone) => zone::wall_clock(zone, after),
        };
        start
            .into_iter()
            .flat_map(move |start| self.schedule.after(&start))
            .filter_map(move |wall| match &self.zone {
                None => Some(wall),
                Some(zone) => zone::instant(zone, wall),
            })
            .filter(move |occurrence| *occurrence > after)
    }

    pub(crate) fn next_after(&self, after: SystemTime) -> Option<SystemTime> {
        self.after(&after.into()).next().map(Into::into)
    }

    /// `floor` 是一个不晚于 `at` 的 occurrence，返回 `[floor, at]` 内最后一个。
    /// 反向迭代只给出跳跃起点，结果仍由正向迭代确认，与 `after` 算出的毫秒一致；停机很久也不必逐个走过积压。
    pub(crate) fn latest_until(&self, floor: DateTime<Utc>, at: DateTime<Utc>) -> DateTime<Utc> {
        let probe = at + chrono::TimeDelta::milliseconds(1);
        let hint = match &self.zone {
            None => self.schedule.after(&probe).next_back(),
            Some(zone) => zone::wall_clock(zone, probe)
                .and_then(|wall| self.schedule.after(&wall).next_back())
                .and_then(|wall| zone::instant(zone, wall)),
        };
        let walk = |start: DateTime<Utc>| self.after(&start).take_while(|next| *next <= at).last();
        hint.filter(|hint| *hint > floor && *hint <= at)
            .and_then(|hint| walk(hint - chrono::TimeDelta::milliseconds(1)))
            .or_else(|| walk(floor))
            .unwrap_or(floor)
    }
}

#[cfg(test)]
mod tests {
    use crate::{CronSchedule, TriggerError};
    use chrono::{DateTime, TimeZone, Utc};

    fn utc(text: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(text)
            .unwrap()
            .with_timezone(&Utc)
    }

    fn fires(expression: &str, start: &str, count: usize) -> Vec<DateTime<Utc>> {
        CronSchedule::parse(expression)
            .unwrap()
            .compiled()
            .after(&utc(start))
            .take(count)
            .collect()
    }

    #[test]
    fn named_zone_fires_at_local_wall_clock_including_weekday() {
        assert_eq!(
            fires(
                "CRON_TZ=Asia/Shanghai 0 9 * * 1-5",
                "2026-09-25T02:00:00Z",
                2
            ),
            [utc("2026-09-28T01:00:00Z"), utc("2026-09-29T01:00:00Z")]
        );
        assert_eq!(
            fires("CRON_TZ=Asia/Shanghai 0 7 * * 1", "2026-09-26T00:00:00Z", 1),
            [utc("2026-09-27T23:00:00Z")]
        );
    }

    #[test]
    fn spring_forward_gap_skips_the_missing_wall_clock_time() {
        assert_eq!(
            fires(
                "CRON_TZ=America/New_York 0 30 2 * * *",
                "2026-03-07T12:00:00Z",
                2
            ),
            [utc("2026-03-09T06:30:00Z"), utc("2026-03-10T06:30:00Z")]
        );
    }

    #[test]
    fn fall_back_fold_fires_once_at_the_earlier_instant() {
        assert_eq!(
            fires(
                "CRON_TZ=Europe/London 0 30 1 * * *",
                "2026-10-24T12:00:00Z",
                2
            ),
            [utc("2026-10-25T00:30:00Z"), utc("2026-10-26T01:30:00Z")]
        );
        let half_hourly = fires(
            "CRON_TZ=Europe/London 0 0,30 * * * *",
            "2026-10-24T23:45:00Z",
            4,
        );
        assert_eq!(
            half_hourly,
            [
                utc("2026-10-25T00:00:00Z"),
                utc("2026-10-25T00:30:00Z"),
                utc("2026-10-25T02:00:00Z"),
                utc("2026-10-25T02:30:00Z")
            ]
        );
    }

    #[test]
    fn resuming_inside_the_fold_moves_forward_and_matches_stepwise_iteration() {
        let schedule = CronSchedule::parse("CRON_TZ=Europe/London 0 */15 * * * *").unwrap();
        let compiled = schedule.compiled();
        let second_pass = utc("2026-10-25T01:10:00Z");
        assert_eq!(
            compiled.after(&second_pass).next(),
            Some(utc("2026-10-25T02:00:00Z"))
        );
        let start = utc("2026-10-24T23:50:00Z");
        let batch = compiled.after(&start).take(12).collect::<Vec<_>>();
        let stepwise = std::iter::successors(compiled.after(&start).next(), |previous| {
            compiled.after(previous).next()
        })
        .take(12)
        .collect::<Vec<_>>();
        assert_eq!(batch, stepwise);
        assert!(batch.windows(2).all(|pair| pair[0] < pair[1]));
    }

    #[test]
    fn latest_until_matches_the_last_stepwise_occurrence() {
        for (expression, floor, at) in [
            (
                "* * * * * *",
                "2026-09-26T00:00:00Z",
                "2026-09-26T12:34:56.789Z",
            ),
            (
                "0 9 * * 1-5",
                "2026-09-01T09:00:00Z",
                "2026-09-27T10:00:00Z",
            ),
            (
                "CRON_TZ=Europe/London 0 30 1 * * *",
                "2026-10-20T00:30:00Z",
                "2026-10-26T12:00:00Z",
            ),
            ("0 0 1 1 *", "2026-01-01T00:00:00Z", "2026-06-01T00:00:00Z"),
        ] {
            let compiled = CronSchedule::parse(expression).unwrap().compiled();
            let (floor, at) = (utc(floor), utc(at));
            let stepwise = compiled
                .after(&floor)
                .take_while(|next| *next <= at)
                .last()
                .unwrap_or(floor);
            assert_eq!(compiled.latest_until(floor, at), stepwise, "{expression}");
        }
    }

    #[test]
    fn zone_is_part_of_the_persisted_expression() {
        let plain = CronSchedule::parse("0 9 * * *").unwrap();
        let zoned = CronSchedule::parse("CRON_TZ=asia/shanghai   0 9 * * *").unwrap();
        assert_eq!(zoned.time_zone(), Some("Asia/Shanghai"));
        assert_eq!(plain.time_zone(), None);
        assert_eq!(zoned.normalized(), "CRON_TZ=Asia/Shanghai 0 0 9 * * * *");
        assert_eq!(
            CronSchedule::parse(zoned.normalized())
                .unwrap()
                .normalized(),
            zoned.normalized()
        );
        assert!(!zoned.same_occurrences(&plain));
        assert_ne!(zoned.persisted_expression(), plain.persisted_expression());
        assert_eq!(
            zoned.persisted_expression(),
            "CRON_TZ=Asia/Shanghai 0 0 9 * * * *"
        );
        assert!(!zoned.shadows_crontab());
        let utc_plain = Utc.with_ymd_and_hms(2026, 9, 26, 0, 0, 0).unwrap();
        assert_eq!(
            plain.compiled().after(&utc_plain).next(),
            Some(utc("2026-09-26T09:00:00Z"))
        );
    }

    #[test]
    fn unknown_zones_and_other_prefix_spellings_are_rejected() {
        for expression in [
            "CRON_TZ=Mars/Olympus 0 9 * * *",
            "CRON_TZ= 0 9 * * *",
            "TZ=Asia/Shanghai 0 9 * * *",
            "CRON_TZ=Asia/Shanghai",
        ] {
            assert!(
                matches!(
                    CronSchedule::parse(expression),
                    Err(TriggerError::CronSyntax(_) | TriggerError::CronFields { .. })
                ),
                "{expression}"
            );
        }
    }
}
