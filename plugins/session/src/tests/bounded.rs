use super::support::{body, counter, record, request};
use crate::{
    LoadedRecord, SessionBackend, SessionMetrics, SessionPlugin, SessionRecords, StoredRecord,
};
use axum::http::header::SET_COOKIE;
use axum::http::StatusCode;
use axum::routing::get;
use axum::Router;
use kxed_core::testing::PluginHarness;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use time::OffsetDateTime;
use tower::ServiceExt;
use tower_sessions::session::Id;
use tower_sessions::{session_store, SessionStore};

/// 按原始字节保存的 backend；`raw` 让测试写入 adapter 之外产生的任意字节。
#[derive(Clone, Debug, Default)]
struct RawBackend {
    entries: Arc<Mutex<HashMap<Id, Vec<u8>>>>,
    limits_seen: Arc<Mutex<Vec<usize>>>,
}

impl RawBackend {
    fn raw(&self, id: Id, bytes: Vec<u8>) {
        self.entries.lock().unwrap().insert(id, bytes);
    }

    fn contains(&self, id: &Id) -> bool {
        self.entries.lock().unwrap().contains_key(id)
    }
}

#[async_trait::async_trait]
impl SessionBackend for RawBackend {
    async fn create(&self, id: &Id, record: &StoredRecord) -> session_store::Result<bool> {
        let mut entries = self.entries.lock().unwrap();
        if entries.contains_key(id) {
            return Ok(false);
        }
        entries.insert(*id, record.bytes.clone());
        Ok(true)
    }

    async fn save(&self, id: &Id, record: &StoredRecord) -> session_store::Result<()> {
        self.entries
            .lock()
            .unwrap()
            .insert(*id, record.bytes.clone());
        Ok(())
    }

    async fn load(&self, id: &Id, max_bytes: usize) -> session_store::Result<LoadedRecord> {
        self.limits_seen.lock().unwrap().push(max_bytes);
        Ok(match self.entries.lock().unwrap().get(id) {
            None => LoadedRecord::Missing,
            Some(bytes) if bytes.len() > max_bytes => LoadedRecord::Oversized,
            Some(bytes) => LoadedRecord::Encoded(bytes.clone()),
        })
    }

    async fn delete(&self, id: &Id) -> session_store::Result<()> {
        self.entries.lock().unwrap().remove(id);
        Ok(())
    }
}

/// 超限判断只看 backend 报告的原始字节：内容不可解码也不会走到解码，cookie 换发新 session。
#[tokio::test]
async fn oversized_raw_bytes_are_rejected_before_decoding() {
    let backend = RawBackend::default();
    let mut running = PluginHarness::new()
        .config_override("session.max_record_bytes", 256)
        .plugin(SessionPlugin::with_backend(backend.clone()))
        .boot_http(Router::new().route("/", get(counter)), None)
        .await
        .unwrap();
    let metrics = running.state::<SessionMetrics>().unwrap();
    let stale = record(OffsetDateTime::now_utc()).id;
    backend.raw(stale, vec![0xff; 4_096]);
    let cookie = format!("id={stale}");
    let response = running
        .http()
        .unwrap()
        .oneshot(request(Some(&cookie)))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let set_cookie = response.headers()[SET_COOKIE].to_str().unwrap().to_owned();
    assert!(!set_cookie.contains(&stale.to_string()), "{set_cookie}");
    assert_eq!(body(response.into_body()).await, "0");
    assert!(!backend.contains(&stale));
    assert_eq!(metrics.record_load_rejects(), 1);
    assert!(backend
        .limits_seen
        .lock()
        .unwrap()
        .iter()
        .all(|seen| *seen == 256));
    running.shutdown().await.unwrap();
}

/// backend 忽略上限直接返回超长字节时，adapter 仍在解码前拒绝。
#[tokio::test]
async fn an_encoded_result_above_the_limit_is_still_rejected() {
    #[derive(Debug)]
    struct Unbounded(RawBackend);

    #[async_trait::async_trait]
    impl SessionBackend for Unbounded {
        async fn create(&self, id: &Id, record: &StoredRecord) -> session_store::Result<bool> {
            self.0.create(id, record).await
        }

        async fn save(&self, id: &Id, record: &StoredRecord) -> session_store::Result<()> {
            self.0.save(id, record).await
        }

        async fn load(&self, id: &Id, _: usize) -> session_store::Result<LoadedRecord> {
            self.0.load(id, usize::MAX).await
        }

        async fn delete(&self, id: &Id) -> session_store::Result<()> {
            self.0.delete(id).await
        }
    }

    let backend = RawBackend::default();
    let store = SessionRecords::new(Unbounded(backend.clone()));
    let id = record(OffsetDateTime::now_utc()).id;
    backend.raw(id, vec![b'x'; 16_385]);
    assert_eq!(store.load(&id).await.unwrap(), None);
    assert!(!backend.contains(&id));
}

/// 写入 backend 的字节就是被计量的 record，读回得到同一份数据。
#[tokio::test]
async fn stored_bytes_are_the_measured_record_and_round_trip() {
    let backend = RawBackend::default();
    let store = SessionRecords::new(backend.clone());
    let mut current = record(OffsetDateTime::now_utc() + time::Duration::minutes(1));
    current
        .data
        .insert("counter".to_string(), serde_json::json!(7));
    store.create(&mut current).await.unwrap();
    let bytes = backend.entries.lock().unwrap()[&current.id].clone();
    assert!(bytes.len() <= 16_384);
    let loaded = store.load(&current.id).await.unwrap().unwrap();
    assert_eq!(loaded.data, current.data);
    assert_eq!(loaded.id, current.id);
}
