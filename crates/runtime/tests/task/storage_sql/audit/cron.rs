use super::{RECORDS, admin, audit_row, by, user};
use crate::support::{DatabaseFixture, admission, declaration};
use bytes::Bytes;
use kxed_core::audit::Actor;
use kxed_runtime::task::storage::{CronAdmission, CronAdvance, CronStore, TaskStore};
use std::time::Duration;

const SCHEDULES: &str = "kxed_cron_schedules";
const OCCURRENCES: &str = "kxed_cron_occurrences";

pub(super) fn schedule(actor: Actor) -> CronAdmission {
    CronAdmission {
        id: uuid::Uuid::new_v4().simple().to_string().parse().unwrap(),
        task_type: declaration(),
        input: Bytes::from_static(b"audited cron"),
        fingerprint: *blake3::hash(b"audited cron").as_bytes(),
        first_due_unix_ms: 0,
        actor,
    }
}

#[tokio::test]
async fn cancelling_a_schedule_soft_deletes_it_and_registering_again_restores_it() {
    let fixture = DatabaseFixture::new().await;
    let input = schedule(user("5"));
    let registered = fixture.store.register_cron(input.clone()).await.unwrap();
    assert_eq!(registered.admission.actor, user("5"));
    let key = input.id.to_string();
    let created = audit_row(
        &fixture.database,
        &fixture.namespace,
        SCHEDULES,
        "id",
        key.clone(),
    )
    .await;
    assert_eq!(created.created_by, by(5, "user"));
    assert_eq!(created.updated_by, by(5, "user"));
    assert_eq!(created.created_at, created.updated_at);
    assert_eq!(created.deleted_at, None);

    assert!(
        fixture
            .store
            .cancel_cron(
                input.id,
                registered.incarnation,
                Duration::from_secs(60),
                admin()
            )
            .await
            .unwrap()
    );
    let cancelled = audit_row(
        &fixture.database,
        &fixture.namespace,
        SCHEDULES,
        "id",
        key.clone(),
    )
    .await;
    assert_eq!(cancelled.created_by, by(5, "user"));
    assert_eq!(cancelled.updated_by, by(9, "admin"));
    assert!(cancelled.deleted_at.is_some());
    assert_eq!(cancelled.deleted_by, (Some(9), Some("admin".to_owned())));

    let mut again = input.clone();
    again.actor = user("6");
    let restored = fixture.store.register_cron(again).await.unwrap();
    assert!(!restored.cancelled);
    assert_ne!(restored.incarnation, registered.incarnation);
    assert_eq!(restored.admission.actor, user("5"));
    let written = audit_row(&fixture.database, &fixture.namespace, SCHEDULES, "id", key).await;
    assert_eq!(written.created_by, by(5, "user"));
    assert_eq!(written.created_at, created.created_at);
    assert_eq!(written.updated_by, by(6, "user"));
    assert_eq!(written.deleted_at, None);
    assert_eq!(written.deleted_by, (None, None));
    let stored = fixture.store.get_cron(input.id).await.unwrap().unwrap();
    assert_eq!(stored.admission.actor, user("5"));
}

#[tokio::test]
async fn advancing_records_cron_on_the_schedule_and_as_the_occurrence_creator() {
    let fixture = DatabaseFixture::new().await;
    let record = fixture
        .store
        .register_cron(schedule(user("5")))
        .await
        .unwrap();
    let mut task = admission();
    task.actor = Actor::cron();
    let advance = CronAdvance {
        id: record.admission.id,
        incarnation: record.incarnation,
        scheduled_unix_ms: record.next_due_unix_ms.unwrap(),
        next_due_unix_ms: Some(1_000),
        task: task.clone(),
        retention: Duration::from_secs(60),
        admit: true,
    };
    assert!(fixture.store.advance_cron(advance).await.unwrap());

    let schedule_row = audit_row(
        &fixture.database,
        &fixture.namespace,
        SCHEDULES,
        "id",
        record.admission.id.to_string(),
    )
    .await;
    assert_eq!(schedule_row.created_by, by(5, "user"));
    assert_eq!(schedule_row.updated_by, by(0, "cron"));
    let occurrence = audit_row(
        &fixture.database,
        &fixture.namespace,
        OCCURRENCES,
        "task_id",
        task.id.to_string(),
    )
    .await;
    assert_eq!(occurrence.created_by, by(0, "cron"));
    assert_eq!(occurrence.updated_by, by(0, "cron"));
    assert_eq!(occurrence.created_at, occurrence.updated_at);
    let occurrence_task = audit_row(
        &fixture.database,
        &fixture.namespace,
        RECORDS,
        "id",
        task.id.to_string(),
    )
    .await;
    assert_eq!(occurrence_task.created_by, by(0, "cron"));
    assert_eq!(occurrence_task.updated_by, by(0, "cron"));
    assert_eq!(occurrence_task.created_at, occurrence_task.updated_at);
    let stored = fixture.store.get(task.id).await.unwrap().unwrap();
    assert_eq!(stored.admission.actor, Actor::cron());
    let stored = fixture
        .store
        .get_cron(record.admission.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored.admission.actor, user("5"));
}
