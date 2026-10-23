use super::support::{counter, oversized_record, record, request};
use crate::{
    LoadedRecord, MemorySessionStore, SessionBackend, SessionClass, SessionKey, SessionPlugin,
    SessionReader, SessionRecords, StoredRecord,
};
use axum::http::StatusCode;
use axum::routing::get;
use axum::Router;
use kxed_core::testing::PluginHarness;
use serde_json::json;
use time::OffsetDateTime;
use tower::ServiceExt;
use tower_sessions::session::Id;
use tower_sessions::{session_store, SessionStore};

/// 满载后新 session 必须留下：cookie 已经下发，丢掉的只能是最久未访问的旧 session。
#[tokio::test]
async fn a_full_memory_store_keeps_the_newest_sessions_and_its_capacity() {
    let store = SessionRecords::new(MemorySessionStore::new(4, 4));
    let mut ids = Vec::new();
    for _ in 0..64 {
        let mut next = record(OffsetDateTime::now_utc() + time::Duration::minutes(1));
        store.create(&mut next).await.unwrap();
        ids.push(next.id);
    }
    // count 先结算 moka 推迟的淘汰，之后读到的就是淘汰后的内容。
    assert_eq!(store.count().await.unwrap(), Some(4));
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
    let store = SessionRecords::new(MemorySessionStore::new(1, 1));
    let mut expiring = record(OffsetDateTime::now_utc() + time::Duration::milliseconds(10));
    store.create(&mut expiring).await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    assert!(store.load(&expiring.id).await.unwrap().is_none());
}

#[tokio::test]
async fn installed_reader_observes_store_changes_expiry_and_record_limits() {
    let backend = MemorySessionStore::new(8, 8);
    let mut running = PluginHarness::new()
        .config_override("session.max_record_bytes", 256)
        .plugin(SessionPlugin::backend(backend.clone()))
        .boot()
        .await
        .unwrap();
    let reader = running.state::<SessionReader>().unwrap();
    let store = SessionRecords::new(backend.clone());
    let mut current = record(OffsetDateTime::now_utc() + time::Duration::minutes(1));
    current
        .data
        .insert("account".to_string(), json!({"subject": "alice"}));
    store.create(&mut current).await.unwrap();
    let key = SessionKey::of(&current.id);
    assert_eq!(
        reader.read(key, "account").await.unwrap(),
        Some(json!({"subject": "alice"}))
    );
    assert_eq!(reader.read(key, "missing").await.unwrap(), None);
    let other = SessionKey::of(&Id::default());
    assert_eq!(reader.read(other, "account").await.unwrap(), None);
    store.delete(&current.id).await.unwrap();
    assert_eq!(reader.read(key, "account").await.unwrap(), None);

    current.expiry_date = OffsetDateTime::now_utc() - time::Duration::seconds(1);
    store.save(&current).await.unwrap();
    assert_eq!(reader.read(key, "account").await.unwrap(), None);
    current.expiry_date = OffsetDateTime::now_utc() + time::Duration::minutes(1);
    current
        .data
        .insert("oversized".to_string(), json!("x".repeat(512)));
    store.save(&current).await.unwrap();
    assert_eq!(reader.read(key, "account").await.unwrap(), None);
    assert!(store.load(&current.id).await.unwrap().is_none());
    running.shutdown().await.unwrap();
}

async fn plant_undecodable(backend: &MemorySessionStore, id: &Id) {
    let stored = StoredRecord {
        bytes: b"{\"not\":\"a record\"".to_vec(),
        expiry: OffsetDateTime::now_utc() + time::Duration::minutes(1),
        class: SessionClass::Anonymous,
    };
    backend.save(SessionKey::of(id), &stored).await.unwrap();
}

#[tokio::test]
async fn an_undecodable_record_is_deleted_and_loads_as_absent() {
    let backend = MemorySessionStore::new(4, 4);
    let store = SessionRecords::new(backend.clone());
    let id = Id::default();
    plant_undecodable(&backend, &id).await;
    assert!(store.load(&id).await.unwrap().is_none());
    assert!(matches!(
        backend.load(SessionKey::of(&id), 16_384).await.unwrap(),
        LoadedRecord::Missing
    ));
}

#[tokio::test]
async fn a_cookie_pointing_at_an_undecodable_record_is_replaced_instead_of_failing() {
    let backend = MemorySessionStore::new(4, 4);
    let mut running = PluginHarness::new()
        .plugin(SessionPlugin::backend(backend.clone()))
        .boot_http(Router::new().route("/", get(counter)), None)
        .await
        .unwrap();
    let router = running.http().unwrap();
    let first = router.clone().oneshot(request(None)).await.unwrap();
    let cookie = first
        .headers()
        .get(axum::http::header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    let id: Id = cookie.split_once('=').unwrap().1.parse().unwrap();
    plant_undecodable(&backend, &id).await;

    let response = router.oneshot(request(Some(&cookie))).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(super::support::body(response.into_body()).await, "0");
    running.shutdown().await.unwrap();
}

#[derive(Debug)]
struct NonCloneBackend(MemorySessionStore);

impl SessionBackend for NonCloneBackend {
    async fn create(&self, key: SessionKey, record: &StoredRecord) -> session_store::Result<bool> {
        self.0.create(key, record).await
    }

    async fn save(&self, key: SessionKey, record: &StoredRecord) -> session_store::Result<()> {
        self.0.save(key, record).await
    }

    async fn load(&self, key: SessionKey, max_bytes: usize) -> session_store::Result<LoadedRecord> {
        self.0.load(key, max_bytes).await
    }

    async fn delete(&self, key: SessionKey) -> session_store::Result<()> {
        self.0.delete(key).await
    }
}

#[tokio::test]
async fn plugin_accepts_a_non_clone_custom_backend_and_bounds_its_records() {
    for (limit, route, status) in [
        (16_384, get(counter), StatusCode::OK),
        (
            256,
            get(oversized_record),
            StatusCode::INTERNAL_SERVER_ERROR,
        ),
    ] {
        let mut running = PluginHarness::new()
            .config_override("session.max_record_bytes", limit)
            .plugin(SessionPlugin::backend(NonCloneBackend(
                MemorySessionStore::new(4, 4),
            )))
            .boot_http(Router::new().route("/", route), None)
            .await
            .unwrap();
        let response = running
            .http()
            .unwrap()
            .oneshot(request(None))
            .await
            .unwrap();
        assert_eq!(response.status(), status);
        running.shutdown().await.unwrap();
    }
}
