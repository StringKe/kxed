use super::cron::schedule;
use super::{Isolated, held, user};
use crate::support::admission;
use kxed_core::audit::{Actor, ActorIdKind};
use kxed_runtime::task::TaskStatus;
use kxed_runtime::task::storage::{CronStore, SqlTaskStore, TaskStore, TaskStoreError};
use std::time::Duration;

#[tokio::test]
async fn uuid_and_varchar_actor_ids_round_trip_through_every_write_path() {
    let cases = [
        (
            ActorIdKind::Uuid,
            uuid::Uuid::new_v4().hyphenated().to_string(),
            "42",
        ),
        (
            ActorIdKind::Varchar(16),
            "alice".to_owned(),
            "a-subject-longer-than-16",
        ),
    ];
    for (kind, subject, rejected) in cases {
        let isolated = Isolated::new().await;
        let database = &isolated.database;
        SqlTaskStore::migrate(database, kind).await.unwrap();
        SqlTaskStore::migrate(database, kind).await.unwrap();
        let store = SqlTaskStore::new(database.clone(), "kinds", kind)
            .await
            .unwrap();
        let actor = user(&subject);

        let mut task = admission();
        task.actor = actor.clone();
        store.admit(task.clone()).await.unwrap();
        let stored = store.get(task.id).await.unwrap().unwrap();
        assert_eq!(stored.admission.actor, actor, "{kind:?}");
        let claimed = store.claim(held(1)).await.unwrap().pop().unwrap();
        assert_eq!(claimed.admission.actor, actor, "{kind:?}");
        assert!(store.release(claimed.lease.unwrap()).await.unwrap());

        let mut guest = admission();
        guest.actor = Actor::anonymous("guest").unwrap();
        store.admit(guest.clone()).await.unwrap();
        let stored = store.get(guest.id).await.unwrap().unwrap();
        assert_eq!(stored.admission.actor, guest.actor, "{kind:?}");
        assert_eq!(
            store
                .cancel(
                    guest.id,
                    "cancelled".into(),
                    Duration::from_secs(60),
                    actor.clone()
                )
                .await
                .unwrap(),
            Some(TaskStatus::Cancelled)
        );

        let input = schedule(actor.clone());
        let registered = store.register_cron(input.clone()).await.unwrap();
        assert_eq!(registered.admission.actor, actor, "{kind:?}");
        assert!(
            store
                .cancel_cron(
                    input.id,
                    registered.incarnation,
                    Duration::from_secs(60),
                    actor.clone()
                )
                .await
                .unwrap()
        );
        let restored = store.register_cron(input).await.unwrap();
        assert_eq!(restored.admission.actor, actor, "{kind:?}");

        let mut invalid = admission();
        invalid.actor = user(rejected);
        assert_eq!(
            store.admit(invalid.clone()).await,
            Err(TaskStoreError::InvalidRecord),
            "{kind:?}"
        );
        assert!(store.get(invalid.id).await.unwrap().is_none());
        isolated.close().await;
    }
}
