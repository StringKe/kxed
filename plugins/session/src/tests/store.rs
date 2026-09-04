use super::support::record;
use crate::MokaStore;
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
