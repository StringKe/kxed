use super::{CronMisfire, CronSchedule};

fn frequent(expression: &str) -> bool {
    let now = chrono::DateTime::from_timestamp(1_790_000_000, 0).unwrap();
    CronSchedule::parse(expression)
        .unwrap()
        .catches_up_more_than_once_a_minute_after(now)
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
fn a_frequent_schedule_with_another_misfire_policy_is_not_flagged() {
    let now = chrono::DateTime::from_timestamp(1_790_000_000, 0).unwrap();
    let latest = CronSchedule::parse("*/5 * * * * *")
        .unwrap()
        .with_misfire(CronMisfire::Latest);
    assert!(!latest.catches_up_more_than_once_a_minute_after(now));
}
