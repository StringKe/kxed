use super::support::record;
use crate::{MokaStore, SessionPlugin, SessionStoreHandle};
use kxed_core::testing::PluginHarness;
use serde_json::json;
use time::OffsetDateTime;
use tower_sessions::SessionStore;

#[tokio::test]
async fn memory_store_enforces_capacity_and_record_expiry() {
    let store = MokaStore::new(Some(1));
    let mut first = record(OffsetDateTime::now_utc() + time::Duration::minutes(1));
    store.create(&mut first).await.unwrap();
    let mut ids = vec![first.id];
    for _ in 0..128 {
        let mut next = record(OffsetDateTime::now_utc() + time::Duration::minutes(1));
        store.create(&mut next).await.unwrap();
        ids.push(next.id);
    }
    let mut retained = 0;
    for id in ids {
        retained += usize::from(store.load(&id).await.unwrap().is_some());
    }
    assert!(retained <= 1, "retained {retained} sessions");

    let store = MokaStore::new(Some(1));
    let mut expiring = record(OffsetDateTime::now_utc() + time::Duration::milliseconds(10));
    store.create(&mut expiring).await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    assert!(store.load(&expiring.id).await.unwrap().is_none());
}

#[tokio::test]
async fn installed_reader_observes_store_changes_expiry_and_record_limits() {
    let store = MokaStore::new(Some(8));
    let mut running = PluginHarness::new()
        .config_override("session.max_record_bytes", 256)
        .plugin(SessionPlugin::with_store(store.clone()))
        .boot()
        .await
        .unwrap();
    let reader = running.state::<SessionStoreHandle>().unwrap();
    let mut current = record(OffsetDateTime::now_utc() + time::Duration::minutes(1));
    current
        .data
        .insert("account".to_string(), json!({"subject": "alice"}));
    store.create(&mut current).await.unwrap();
    let id = current.id.to_string();
    assert_eq!(
        reader.read(&id, "account").await.unwrap(),
        Some(json!({"subject": "alice"}))
    );
    assert_eq!(reader.read(&id, "missing").await.unwrap(), None);
    assert_eq!(
        reader.read("not-a-session-id", "account").await.unwrap(),
        None
    );
    store.delete(&current.id).await.unwrap();
    assert_eq!(reader.read(&id, "account").await.unwrap(), None);

    current.expiry_date = OffsetDateTime::now_utc() - time::Duration::seconds(1);
    store.save(&current).await.unwrap();
    assert_eq!(reader.read(&id, "account").await.unwrap(), None);
    current.expiry_date = OffsetDateTime::now_utc() + time::Duration::minutes(1);
    current
        .data
        .insert("oversized".to_string(), json!("x".repeat(512)));
    store.save(&current).await.unwrap();
    assert!(reader.read(&id, "account").await.is_err());
    running.shutdown().await.unwrap();
}
