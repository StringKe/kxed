use super::super::support::{admission, claim, Fixture};
use super::{audit, creator, schedule, task_key};
use kxed_core::audit::{Actor, ActorIdKind};
use kxed_task::storage::{
    CronStore, RedisTaskStore, RedisTaskStoreConfig, TaskStore, TaskStoreError,
};
use kxed_task::TaskStatus;
use serde_json::json;
use std::time::Duration;

#[tokio::test]
#[ignore = "requires KXED_TEST_TASK_REDIS_URL"]
async fn uuid_and_varchar_actor_ids_store_canonical_text_and_reject_other_forms() {
    let cases = [
        (
            ActorIdKind::Uuid,
            "67e55044-10b1-426f-9247-bb680e5fe0c8",
            vec![
                "67E55044-10B1-426F-9247-BB680E5FE0C8",
                "67e5504410b1426f9247bb680e5fe0c8",
                "42",
            ],
        ),
        (
            ActorIdKind::Varchar(16),
            "exactly-16-bytes",
            vec!["exactly-17-bytes!"],
        ),
    ];
    for (kind, subject, rejected) in cases {
        let fixture = Fixture::new().await;
        let config = RedisTaskStoreConfig {
            actor_id: kind,
            ..fixture.config.clone()
        };
        let store = RedisTaskStore::connect(config).await.unwrap();
        let actor = Actor::new("admin", subject).unwrap();
        let mut task = admission();
        task.actor = actor.clone();
        store.admit(task.clone()).await.unwrap();
        let key = task_key(&fixture, task.id);
        assert_eq!(creator(&fixture, &key).await, json!([subject, "admin"]));
        let stored = store.get(task.id).await.unwrap().unwrap();
        assert_eq!(stored.admission.actor, actor, "{kind:?}");
        let claimed = store.claim(claim(1)).await.unwrap().pop().unwrap();
        assert_eq!(claimed.admission.actor, actor, "{kind:?}");
        let guest = Actor::anonymous("guest").unwrap();
        let retention = Duration::from_secs(5);
        let cancelled = store
            .cancel(task.id, "cancelled".into(), retention, guest.clone())
            .await;
        assert_eq!(cancelled, Ok(Some(TaskStatus::Cancelled)), "{kind:?}");
        assert_eq!(audit(&fixture, &key).await["ub"], json!(["", "guest"]));

        let mut anonymous = admission();
        anonymous.actor = guest.clone();
        store.admit(anonymous.clone()).await.unwrap();
        let key = task_key(&fixture, anonymous.id);
        assert_eq!(creator(&fixture, &key).await, json!(["", "guest"]));
        let stored = store.get(anonymous.id).await.unwrap().unwrap();
        assert_eq!(stored.admission.actor, guest, "{kind:?}");

        let input = schedule(actor.clone());
        let registered = store.register_cron(input.clone()).await.unwrap();
        assert_eq!(registered.admission.actor, actor, "{kind:?}");
        let key = format!("{}:cron:{}", fixture.base(), input.id);
        assert_eq!(audit(&fixture, &key).await["cb"], json!([subject, "admin"]));

        for subject in rejected {
            let other = Actor::new("admin", subject).unwrap();
            let mut invalid = admission();
            invalid.actor = other.clone();
            let admitted = store.admit(invalid.clone()).await;
            assert_eq!(admitted, Err(TaskStoreError::InvalidRecord), "{subject}");
            assert!(store.get(invalid.id).await.unwrap().is_none());
            let registered = store.register_cron(schedule(other)).await;
            assert_eq!(registered.err(), Some(TaskStoreError::InvalidRecord));
        }
        store.close().await.unwrap();
        fixture.close().await;
    }
}
