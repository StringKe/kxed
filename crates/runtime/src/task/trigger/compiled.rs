use super::engine::Schedule;
use super::zone;
use jiff::tz::TimeZone;
use jiff::Timestamp;
use std::time::SystemTime;

/// 内存与持久两条路径都从这里取下一次 occurrence，二者对同一计划算出相同的毫秒，occurrence id 才一致。
pub(crate) struct CompiledCron {
    pub(super) schedule: Schedule,
    pub(super) zone: Option<TimeZone>,
}

impl CompiledCron {
    /// 严格晚于 `after` 的 occurrence，按 UTC 单调递增。
    pub(crate) fn after(&self, after: &Timestamp) -> impl Iterator<Item = Timestamp> + '_ {
        let after = *after;
        let start = match &self.zone {
            None => Some(after.to_zoned_datetime(TimeZone::UTC).datetime()),
            Some(zone) => zone::wall_clock(zone, after),
        };
        start
            .into_iter()
            .flat_map(move |start| {
                std::iter::successors(self.schedule.next_after(start), |previous| {
                    self.schedule.next_after(*previous)
                })
            })
            .filter_map(move |wall| match &self.zone {
                None => Some(TimeZone::UTC.to_zoned_datetime(wall).ok()?.timestamp()),
                Some(zone) => zone::instant(zone, wall),
            })
            .filter(move |occurrence| *occurrence > after)
    }

    pub(crate) fn next_after(&self, after: SystemTime) -> Option<SystemTime> {
        let start = Timestamp::try_from(after).ok()?;
        self.after(&start)
            .next()
            .and_then(|at| SystemTime::try_from(at).ok())
    }

    /// `floor` 是一个不晚于 `at` 的 occurrence，返回 `[floor, at]` 内最后一个。
    /// 反向迭代只给出跳跃起点，结果仍由正向迭代确认，与 `after` 算出的毫秒一致；停机很久也不必逐个走过积压。
    pub(crate) fn latest_until(&self, floor: Timestamp, at: Timestamp) -> Timestamp {
        let probe = at
            .checked_add(jiff::SignedDuration::from_nanos(1_000_000))
            .unwrap_or(at);
        let hint = match &self.zone {
            None => self
                .schedule
                .previous_at_or_before(probe.to_zoned_datetime(TimeZone::UTC).datetime())
                .and_then(|wall| TimeZone::UTC.to_zoned_datetime(wall).ok())
                .map(|zoned| zoned.timestamp()),
            Some(zone) => zone::wall_clock(zone, probe)
                .and_then(|wall| self.schedule.previous_at_or_before(wall))
                .and_then(|wall| zone::instant(zone, wall)),
        };
        let walk = |start: Timestamp| self.after(&start).take_while(|next| *next <= at).last();
        hint.filter(|hint| *hint > floor && *hint <= at)
            .and_then(|hint| {
                hint.checked_sub(jiff::SignedDuration::from_nanos(1_000_000))
                    .ok()
                    .and_then(walk)
            })
            .or_else(|| walk(floor))
            .unwrap_or(floor)
    }

    /// 触发集合与墙钟解释都相同即视为同一计划。
    pub(crate) fn same_occurrences(&self, other: &Self) -> bool {
        self.zone.as_ref().map(TimeZone::iana_name) == other.zone.as_ref().map(TimeZone::iana_name)
            && self.schedule.same_occurrences(&other.schedule)
    }
}

#[cfg(test)]
mod tests {
    use crate::task::{CronSchedule, TriggerError};
    use jiff::Timestamp;
    use std::str::FromStr;

    fn ts(text: &str) -> Timestamp {
        Timestamp::from_str(text).unwrap()
    }

    fn fires(expression: &str, start: &str, count: usize) -> Vec<String> {
        CronSchedule::parse(expression)
            .unwrap()
            .compiled()
            .after(&ts(start))
            .take(count)
            .map(|at| at.to_string())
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
            ["2026-09-28T01:00:00Z", "2026-09-29T01:00:00Z"]
        );
        assert_eq!(
            fires("CRON_TZ=Asia/Shanghai 0 7 * * 1", "2026-09-26T00:00:00Z", 1),
            ["2026-09-27T23:00:00Z"]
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
            ["2026-03-09T06:30:00Z", "2026-03-10T06:30:00Z"]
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
            ["2026-10-25T00:30:00Z", "2026-10-26T01:30:00Z"]
        );
        assert_eq!(
            fires(
                "CRON_TZ=Europe/London 0 0,30 * * * *",
                "2026-10-24T23:45:00Z",
                4
            ),
            [
                "2026-10-25T00:00:00Z",
                "2026-10-25T00:30:00Z",
                "2026-10-25T02:00:00Z",
                "2026-10-25T02:30:00Z"
            ]
        );
    }

    #[test]
    fn resuming_inside_the_fold_moves_forward_and_matches_stepwise_iteration() {
        let schedule = CronSchedule::parse("CRON_TZ=Europe/London 0 */15 * * * *").unwrap();
        let compiled = schedule.compiled();
        let second_pass = ts("2026-10-25T01:10:00Z");
        assert_eq!(
            compiled.after(&second_pass).next().map(|at| at.to_string()),
            Some("2026-10-25T02:00:00Z".to_owned())
        );
        let start = ts("2026-10-24T23:50:00Z");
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
                "2026-09-26T12:34:56Z",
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
            let (floor, at) = (ts(floor), ts(at));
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
        assert_eq!(
            plain
                .compiled()
                .after(&ts("2026-09-26T00:00:00Z"))
                .next()
                .map(|at| at.to_string()),
            Some("2026-09-26T09:00:00Z".to_owned())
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
