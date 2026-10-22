use super::{CronMisfire, CronSchedule};

fn now() -> chrono::DateTime<chrono::Utc> {
    chrono::DateTime::from_timestamp(1_790_000_000, 0).unwrap()
}

fn frequent(expression: &str) -> bool {
    CronSchedule::parse(expression)
        .unwrap()
        .with_misfire(CronMisfire::CatchUp)
        .catches_up_more_than_once_a_minute_after(now())
}

#[test]
fn a_five_second_heartbeat_catches_up_more_than_once_a_minute() {
    assert!(frequent("*/5 * * * * *"));
}

#[test]
fn a_once_a_minute_schedule_is_not_flagged() {
    assert!(!frequent("0 * * * * *"));
}

#[test]
fn two_firings_clustered_at_the_top_of_each_hour_are_not_flagged() {
    assert!(!frequent("0,30 0 * * * *"));
}

/// 便捷构造与手写表达式是同一个计划：normalized 形式相同，经 `parse_normalized` 读回仍相同。
#[test]
fn hourly_at_daily_at_and_weekly_at_match_the_written_expressions() {
    let cases = [
        (CronSchedule::hourly_at(15), "0 15 * * * *"),
        (CronSchedule::daily_at(9, 30), "0 30 9 * * *"),
        (CronSchedule::weekly_at(1, 8, 0), "0 0 8 * * MON"),
        (CronSchedule::weekly_at(7, 23, 59), "0 59 23 * * SUN"),
    ];
    for (built, written) in cases {
        let (built, written) = (built.unwrap(), CronSchedule::parse(written).unwrap());
        assert_eq!(built.normalized(), written.normalized());
        assert!(built.same_occurrences(&written), "{}", built.as_str());
        let reread = CronSchedule::parse_normalized(built.normalized().to_owned()).unwrap();
        assert_eq!(reread.normalized(), built.normalized());
    }
}

#[test]
fn hourly_at_daily_at_and_weekly_at_reject_out_of_range_fields() {
    let refused = [
        CronSchedule::hourly_at(60),
        CronSchedule::daily_at(24, 0),
        CronSchedule::daily_at(0, 60),
        CronSchedule::weekly_at(0, 9, 0),
        CronSchedule::weekly_at(8, 9, 0),
        CronSchedule::weekly_at(1, 24, 0),
    ];
    for result in refused {
        let error = result.unwrap_err();
        assert!(error.to_string().contains("must be in"), "{error}");
    }
}

#[test]
fn a_frequent_schedule_under_the_default_latest_misfire_is_not_flagged() {
    let heartbeat = CronSchedule::parse("*/5 * * * * *").unwrap();
    assert_eq!(heartbeat.misfire(), CronMisfire::Latest);
    assert!(!heartbeat.catches_up_more_than_once_a_minute_after(now()));
    let skip = heartbeat.with_misfire(CronMisfire::Skip);
    assert!(!skip.catches_up_more_than_once_a_minute_after(now()));
}
