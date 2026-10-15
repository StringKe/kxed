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

#[test]
fn a_frequent_schedule_under_the_default_latest_misfire_is_not_flagged() {
    let heartbeat = CronSchedule::parse("*/5 * * * * *").unwrap();
    assert_eq!(heartbeat.misfire(), CronMisfire::Latest);
    assert!(!heartbeat.catches_up_more_than_once_a_minute_after(now()));
    let skip = heartbeat.with_misfire(CronMisfire::Skip);
    assert!(!skip.catches_up_more_than_once_a_minute_after(now()));
}
