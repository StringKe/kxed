use super::{Template, ZONED_FORMAT};
use crate::task::{CronMisfire, CronOverlap, CronSchedule, TaskMode, TaskOptions};
use bytes::Bytes;
use std::str::FromStr;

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
    FromStr::from_str(text)
        .map(|at: jiff::Timestamp| at.as_millisecond())
        .unwrap()
}

#[test]
fn zoned_template_round_trips_and_fires_like_the_runtime_schedule() {
    let zoned = template("CRON_TZ=Europe/London 0 30 1 * * *");
    assert_eq!(zoned.format, ZONED_FORMAT);
    assert!(zoned.legacy_encoding().unwrap().is_none());
    assert!(!zoned.awaits_claim() && !zoned.fires_like_legacy());
    let decoded = Template::decode(&zoned.encode().unwrap()).unwrap();
    assert_eq!(decoded.schedule, zoned.schedule);
    assert!(decoded.is_same_plan(&zoned));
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
        from_runtime.map(|next| jiff::Timestamp::try_from(next).unwrap().as_millisecond()),
        Some(second)
    );
}

#[test]
fn zone_changes_the_persisted_plan() {
    let plain = template("30 1 * * *");
    let zoned = template("CRON_TZ=Europe/London 30 1 * * *");
    assert!(!zoned.is_same_plan(&plain));
    let options = plain.options().unwrap();
    assert_ne!(
        crate::task::cron::schedule_id::derive_schedule_id_parts(
            "t",
            1,
            &plain.schedule.persisted_expression(),
            &plain.payload,
            &options
        ),
        crate::task::cron::schedule_id::derive_schedule_id_parts(
            "t",
            1,
            &zoned.schedule.persisted_expression(),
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
    assert!(!runtime.is_same_plan(&app));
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
fn the_app_generation_round_trips_only_behind_the_marker() {
    let base = || template("*/5 * * * *").with_name("digest");
    let current = base().managed(true).generation(7);
    let decoded = Template::decode(&current.encode().unwrap()).unwrap();
    assert!(decoded.is_managed());
    assert_eq!(decoded.declared_generation(), 7);
    assert!(decoded.is_same_plan(&current));

    let unversioned = base().managed(true);
    let decoded = Template::decode(&unversioned.encode().unwrap()).unwrap();
    assert_eq!(decoded.declared_generation(), 0);
    assert!(!decoded.is_same_plan(&current));
    assert!(decoded.generation(7).is_same_plan(&current));

    let runtime = base().generation(7);
    assert_eq!(runtime.declared_generation(), 0);
    assert_eq!(runtime.encode().unwrap(), base().encode().unwrap());
    assert_eq!(
        current.id("t", 1).unwrap(),
        base().id("t", 1).unwrap(),
        "the generation is not part of a named id"
    );
    assert_eq!(current.managed(false).declared_generation(), 0);
}

#[test]
fn a_generation_without_the_app_marker_is_corrupt() {
    let mut bytes = template("*/5 * * * *")
        .with_name("digest")
        .encode()
        .unwrap()
        .to_vec();
    bytes.extend_from_slice(&[0, 7]);
    assert!(Template::decode(&bytes).is_err());
    bytes.truncate(bytes.len() - 2);
    bytes.extend_from_slice(&[1, 7]);
    assert_eq!(Template::decode(&bytes).unwrap().declared_generation(), 7);
}

fn with_policy(misfire: CronMisfire, overlap: CronOverlap) -> Template {
    let schedule = CronSchedule::parse("*/5 * * * *")
        .unwrap()
        .with_misfire(misfire)
        .with_overlap(overlap)
        .persisted();
    let options = TaskOptions::default().with_max_result(4096);
    Template::new(
        TaskMode::Normal,
        schedule,
        Bytes::from_static(b"payload"),
        &options,
    )
}

#[test]
fn misfire_and_overlap_round_trip_and_default_bytes_stay_unchanged() {
    let plain = template("*/5 * * * *");
    let default = with_policy(CronMisfire::Latest, CronOverlap::Allow);
    assert_eq!(default.encode().unwrap(), plain.encode().unwrap());
    assert_eq!(default.id("t", 1).unwrap(), plain.id("t", 1).unwrap());
    assert_eq!(plain.misfire(), CronMisfire::Latest);
    for (misfire, overlap) in [
        (CronMisfire::CatchUp, CronOverlap::Allow),
        (CronMisfire::Latest, CronOverlap::Queue),
        (CronMisfire::Skip, CronOverlap::Skip),
    ] {
        let chosen = with_policy(misfire, overlap);
        let decoded = Template::decode(&chosen.encode().unwrap()).unwrap();
        assert_eq!((decoded.misfire(), decoded.overlap()), (misfire, overlap));
        assert!(decoded.is_same_plan(&chosen) && !decoded.is_same_plan(&plain));
        assert_ne!(chosen.id("t", 1).unwrap(), plain.id("t", 1).unwrap());
        let named = with_policy(misfire, overlap)
            .with_name("digest")
            .managed(true)
            .generation(3);
        let decoded = Template::decode(&named.encode().unwrap()).unwrap();
        assert_eq!(decoded.name(), Some("digest"));
        assert_eq!(decoded.declared_generation(), 3);
        assert_eq!((decoded.misfire(), decoded.overlap()), (misfire, overlap));
        let default_named = template("*/5 * * * *").with_name("digest");
        assert_eq!(
            named.id("t", 1).unwrap(),
            default_named.id("t", 1).unwrap(),
            "a named id ignores the policy"
        );
        let policy_only = decoded.with_policy_of(&default_named).managed(false);
        assert!(policy_only.is_same_plan(&default_named));
    }
    let mut unknown = with_policy(CronMisfire::CatchUp, CronOverlap::Allow)
        .encode()
        .unwrap()
        .to_vec();
    *unknown.last_mut().unwrap() = 9;
    assert!(Template::decode(&unknown).is_err());
}

#[test]
fn a_named_template_accepts_the_longest_name_and_rejects_a_longer_one() {
    let longest = "n".repeat(crate::task::MAX_CRON_NAME_BYTES);
    let fits = template("*/5 * * * *").with_name(&longest).managed(true);
    let decoded = Template::decode(&fits.encode().unwrap()).unwrap();
    assert_eq!(decoded.name(), Some(longest.as_str()));
    let longer = template("*/5 * * * *").with_name(&format!("{longest}n"));
    assert!(Template::decode(&longer.encode().unwrap()).is_err());
}
