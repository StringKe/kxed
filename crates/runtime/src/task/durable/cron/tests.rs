use super::template::Template;
use crate::task::cron::schedule_id::{derive_named_schedule_id, derive_schedule_id_parts};
use crate::task::{CronSchedule, TaskMode, TaskOptions};
use bytes::Bytes;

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

#[test]
fn an_unnamed_template_keeps_its_encoding_and_content_id() {
    let plain = template("*/5 * * * *");
    let encoded = plain.encode().unwrap();
    let decoded = Template::decode(&encoded).unwrap();
    assert_eq!(decoded.name(), None);
    assert!(decoded.is_same_plan(&plain));
    assert_eq!(decoded.encode().unwrap(), encoded);
    let content = derive_schedule_id_parts(
        "t",
        1,
        &plain.schedule.persisted_expression(),
        &plain.payload,
        &plain.options().unwrap(),
    );
    assert_eq!(decoded.id("t", 1).unwrap(), content);
}

#[test]
fn a_named_template_round_trips_and_derives_its_id_from_the_name() {
    let every_five = template("*/5 * * * *").with_name("digest");
    let every_ten = template("*/10 * * * *").with_name("digest");
    let decoded = Template::decode(&every_five.encode().unwrap()).unwrap();
    assert_eq!(decoded.name(), Some("digest"));
    assert!(decoded.is_same_plan(&every_five));
    assert!(!decoded.is_same_plan(&every_ten));
    assert!(!decoded.is_same_plan(&template("*/5 * * * *")));
    let named = derive_named_schedule_id("t", 1, "digest");
    assert_eq!(decoded.id("t", 1).unwrap(), named);
    assert_eq!(every_ten.id("t", 1).unwrap(), named);
}

#[test]
fn a_stored_name_outside_the_bound_is_corrupt() {
    let empty = template("*/5 * * * *").with_name("");
    assert!(Template::decode(&empty.encode().unwrap()).is_err());
    let long = template("*/5 * * * *").with_name(&"n".repeat(crate::task::MAX_CRON_NAME_BYTES + 1));
    assert!(Template::decode(&long.encode().unwrap()).is_err());
}
