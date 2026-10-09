use super::support::{admission, declaration};
use bytes::Bytes;
use kxed_core::audit::Actor;
use kxed_task::storage::{CronAdmission, CronAdvance, CronOccurrenceQuery, StoredCronSchedule};
use std::time::Duration;

mod retention;
mod validation;

fn schedule(first: i64) -> CronAdmission {
    CronAdmission {
        id: uuid::Uuid::new_v4().simple().to_string().parse().unwrap(),
        task_type: declaration(),
        input: Bytes::from_static(b"cron template"),
        fingerprint: *blake3::hash(b"cron template").as_bytes(),
        first_due_unix_millis: first,
        actor: Actor::system(),
    }
}

fn advance(record: &StoredCronSchedule, next: Option<i64>) -> CronAdvance {
    CronAdvance {
        id: record.admission.id,
        incarnation: record.incarnation,
        scheduled_unix_millis: record.next_due_unix_millis.unwrap(),
        next_due_unix_millis: next,
        task: admission(),
        retention: Duration::from_secs(60),
        admit: true,
    }
}

fn occurrences(record: &StoredCronSchedule) -> CronOccurrenceQuery {
    CronOccurrenceQuery {
        id: record.admission.id,
        incarnation: record.incarnation,
        after: None,
        limit: 32,
    }
}
