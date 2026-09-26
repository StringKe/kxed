use super::support::record;
use crate::{MokaStore, SessionPlugin, SessionStoreHandle};
use kxed_core::testing::PluginHarness;
use serde_json::json;
use time::OffsetDateTime;
use tower_sessions::SessionStore;

/// 满载后新 session 必须留下：cookie 已经下发，丢掉的只能是最久未访问的旧 session。
#[tokio::test]
async fn a_full_memory_store_keeps_the_newest_sessions_and_its_capacity() {
    let store = MokaStore::new(Some(4));
    let mut ids = Vec::new();
    for _ in 0..64 {
        let mut next = record(OffsetDateTime::now_utc() + time::Duration::minutes(1));
        store.create(&mut next).await.unwrap();
        ids.push(next.id);
    }
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    for _ in 0..64 {
        let unknown = record(OffsetDateTime::now_utc()).id;
        assert!(store.load(&unknown).await.unwrap().is_none());
    }
    for id in &ids[60..] {
        assert!(
            store.load(id).await.unwrap().is_some(),
            "newest session {id} was dropped"
        );
    }
    let mut retained = 0;
    for id in &ids {
        retained += usize::from(store.load(id).await.unwrap().is_some());
    }
    assert_eq!(retained, 4);
}

#[tokio::test]
async fn memory_store_expires_records_at_their_expiry_date() {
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
    assert_eq!(reader.read(&id, "account").await.unwrap(), None);
    assert!(store.load(&current.id).await.unwrap().is_none());
    running.shutdown().await.unwrap();
}
