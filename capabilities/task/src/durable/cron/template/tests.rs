use super::{Template, ZONED_FORMAT};
use crate::{CronSchedule, TaskMode, TaskOptions};
use bytes::Bytes;
use chrono::DateTime;

fn template(expression: &str) -> Template {
    let options = TaskOptions::default().with_max_result(4096);
    let schedule = CronSchedule::parse(expression).unwrap().persisted();
    Template::new(
        TaskMode::Normal,
        schedule,
        Bytes::from_static(b"payload"),
        &options,
    )
}

fn millis(text: &str) -> i64 {
    DateTime::parse_from_rfc3339(text)
        .unwrap()
        .timestamp_millis()
}

#[test]
fn zoned_template_round_trips_and_fires_like_the_runtime_schedule() {
    let zoned = template("CRON_TZ=Europe/London 0 30 1 * * *");
    assert_eq!(zoned.format, ZONED_FORMAT);
    assert!(zoned.legacy_encoding().unwrap().is_none());
    assert!(!zoned.awaits_claim() && !zoned.fires_like_legacy());
    let decoded = Template::decode(&zoned.encode().unwrap()).unwrap();
    assert_eq!(decoded.schedule, zoned.schedule);
    assert!(decoded.same_plan(&zoned));
    let first = decoded
        .next_after(millis("2026-10-24T12:00:00Z"))
        .unwrap()
        .unwrap();
    assert_eq!(first, millis("2026-10-25T00:30:00Z"));
    let second = decoded.next_after(first).unwrap().unwrap();
    assert_eq!(second, millis("2026-10-26T01:30:00Z"));
    let runtime = zoned.schedule.compiled();
    let from_runtime = runtime.next_after(
        std::time::UNIX_EPOCH + std::time::Duration::from_millis(u64::try_from(first).unwrap()),
    );
    assert_eq!(
        from_runtime.map(|next| DateTime::<chrono::Utc>::from(next).timestamp_millis()),
        Some(second)
    );
}

#[test]
fn zone_changes_the_persisted_plan() {
    let plain = template("30 1 * * *");
    let zoned = template("CRON_TZ=Europe/London 30 1 * * *");
    assert!(!zoned.same_plan(&plain));
    let options = plain.options().unwrap();
    assert_ne!(
        crate::cron::identity::derive_schedule_id_parts(
            "t",
            1,
            &plain.schedule.persisted_identity(),
            &plain.payload,
            &options
        ),
        crate::cron::identity::derive_schedule_id_parts(
            "t",
            1,
            &zoned.schedule.persisted_identity(),
            &zoned.payload,
            &options
        )
    );
}

#[test]
fn the_app_marker_round_trips_only_on_named_templates() {
    let unnamed = template("*/5 * * * *").managed(true);
    assert!(!unnamed.is_managed());
    let decoded = Template::decode(&unnamed.encode().unwrap()).unwrap();
    assert!(decoded.name().is_none() && !decoded.is_managed());

    let runtime = template("*/5 * * * *").with_name("digest");
    let app = template("*/5 * * * *").with_name("digest").managed(true);
    assert_ne!(runtime.encode().unwrap(), app.encode().unwrap());
    assert!(!runtime.same_plan(&app));
    let decoded = Template::decode(&app.encode().unwrap()).unwrap();
    assert_eq!(decoded.name(), Some("digest"));
    assert!(decoded.is_managed());
    let decoded = Template::decode(&runtime.encode().unwrap()).unwrap();
    assert_eq!(decoded.name(), Some("digest"));
    assert!(!decoded.is_managed());
    assert_eq!(
        app.id("t", 1).unwrap(),
        runtime.id("t", 1).unwrap(),
        "the marker is not part of a named id"
    );
}

#[test]
fn a_named_template_accepts_the_longest_name_and_rejects_a_longer_one() {
    let longest = "n".repeat(crate::MAX_CRON_NAME_BYTES);
    let fits = template("*/5 * * * *").with_name(&longest).managed(true);
    let decoded = Template::decode(&fits.encode().unwrap()).unwrap();
    assert_eq!(decoded.name(), Some(longest.as_str()));
    let longer = template("*/5 * * * *").with_name(&format!("{longest}n"));
    assert!(Template::decode(&longer.encode().unwrap()).is_err());
}
