use super::{EntityStore, MemoryEntityStore, StoreDelta, StoredEntity};
use kxed_core::audit::Actor;
use kxed_core::auth::{AuthzError, EntityUid};

async fn stores() -> Vec<Box<dyn EntityStore>> {
    vec![
        Box::new(MemoryEntityStore::new()),
        #[cfg(feature = "seaorm")]
        {
            let db = sea_orm::Database::connect("sqlite::memory:").await.unwrap();
            let store = super::SqlEntityStore::new(db);
            store.ensure_schema().await.unwrap();
            Box::new(store)
        },
    ]
}

fn snapshot(authority: &str, revision: u64, group: &str) -> StoreDelta {
    let entity = StoredEntity::new(EntityUid::new("Group", group).unwrap());
    serde_json::from_value(serde_json::json!({
        "authority_id": authority,
        "revision": revision,
        "is_full": true,
        "entities": [entity],
    }))
    .unwrap()
}

#[tokio::test]
async fn local_writes_never_hide_the_next_authoritative_snapshot() -> Result<(), AuthzError> {
    for store in stores().await {
        for revision in 1..=4 {
            for index in 0..=revision {
                let uid = EntityUid::new("Group", format!("local-{index}")).unwrap();
                store
                    .upsert_entity(StoredEntity::new(uid), &Actor::system(), "本地更新")
                    .await?;
            }
            let incoming = snapshot("hub", revision, &format!("remote-{revision}"));
            store.apply_delta(&incoming).await?;
            assert_eq!(
                store.list_entities_by_type("Group").await?,
                incoming.entities
            );
        }
    }
    Ok(())
}

#[tokio::test]
async fn new_authority_can_restart_at_same_or_lower_revision_but_its_replays_do_nothing(
) -> Result<(), AuthzError> {
    for store in stores().await {
        for (index, revision) in [5, 5, 3, 2, 1].into_iter().enumerate() {
            let hub = format!("hub-{index}");
            let incoming = snapshot(&hub, revision, &format!("group-{index}"));
            store.apply_delta(&incoming).await?;
            for replay in [revision, revision - 1] {
                store.apply_delta(&snapshot(&hub, replay, "stale")).await?;
                assert_eq!(
                    store.list_entities_by_type("Group").await?,
                    incoming.entities
                );
            }
        }
    }
    Ok(())
}
