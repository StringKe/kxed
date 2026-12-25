use super::support::{body, counter, record, request};
use crate::session::{
    LoadedRecord, SessionBackend, SessionKey, SessionMetrics, SessionPlugin, SessionRecords,
    StoredRecord,
};
use axum::Router;
use axum::http::StatusCode;
use axum::http::header::SET_COOKIE;
use axum::routing::get;
use kxed_core::testing::PluginHarness;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use time::OffsetDateTime;
use tower::ServiceExt;
use tower_sessions::session::Id;
use tower_sessions::{SessionStore, session_store};

/// 按原始字节保存的 backend；`raw` 让测试写入 adapter 之外产生的任意字节。
#[derive(Clone, Debug, Default)]
struct RawBackend {
    entries: Arc<Mutex<HashMap<SessionKey, Vec<u8>>>>,
    limits_seen: Arc<Mutex<Vec<usize>>>,
}

impl RawBackend {
    fn raw(&self, id: Id, bytes: Vec<u8>) {
        self.entries
            .lock()
            .unwrap()
            .insert(SessionKey::of(&id), bytes);
    }

    fn contains(&self, id: &Id) -> bool {
        self.entries
            .lock()
            .unwrap()
            .contains_key(&SessionKey::of(id))
    }
}

impl SessionBackend for RawBackend {
    async fn create(&self, key: SessionKey, record: &StoredRecord) -> session_store::Result<bool> {
        let mut entries = self.entries.lock().unwrap();
        if entries.contains_key(&key) {
            return Ok(false);
        }
        entries.insert(key, record.bytes.clone());
        Ok(true)
    }

    async fn save(&self, key: SessionKey, record: &StoredRecord) -> session_store::Result<()> {
        self.entries
            .lock()
            .unwrap()
            .insert(key, record.bytes.clone());
        Ok(())
    }

    async fn load(&self, key: SessionKey, max_bytes: usize) -> session_store::Result<LoadedRecord> {
        self.limits_seen.lock().unwrap().push(max_bytes);
        Ok(match self.entries.lock().unwrap().get(&key) {
            None => LoadedRecord::Missing,
            Some(bytes) if bytes.len() > max_bytes => LoadedRecord::Oversized,
            Some(bytes) => LoadedRecord::Encoded(bytes.clone()),
        })
    }

    async fn delete(&self, key: SessionKey) -> session_store::Result<()> {
        self.entries.lock().unwrap().remove(&key);
        Ok(())
    }
}

/// 超限判断只看 backend 报告的原始字节：内容不可解码也不会走到解码，cookie 换发新 session。
#[tokio::test]
async fn oversized_raw_bytes_are_rejected_before_decoding() {
    let backend = RawBackend::default();
    let mut running = PluginHarness::new()
        .config_override("session.max_record_bytes", 256)
        .plugin(SessionPlugin::backend(backend.clone()))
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
    assert_eq!(metrics.record_load_reject_total(), 1);
    assert!(
        backend
            .limits_seen
            .lock()
            .unwrap()
            .iter()
            .all(|seen| *seen == 256)
    );
    running.shutdown().await.unwrap();
}

/// backend 忽略上限直接返回超长字节时，adapter 仍在解码前拒绝。
#[tokio::test]
async fn an_encoded_result_above_the_limit_is_still_rejected() {
    #[derive(Debug)]
    struct Unbounded(RawBackend);

    impl SessionBackend for Unbounded {
        async fn create(
            &self,
            key: SessionKey,
            record: &StoredRecord,
        ) -> session_store::Result<bool> {
            self.0.create(key, record).await
        }

        async fn save(&self, key: SessionKey, record: &StoredRecord) -> session_store::Result<()> {
            self.0.save(key, record).await
        }

        async fn load(&self, key: SessionKey, _: usize) -> session_store::Result<LoadedRecord> {
            self.0.load(key, usize::MAX).await
        }

        async fn delete(&self, key: SessionKey) -> session_store::Result<()> {
            self.0.delete(key).await
        }
    }

    let backend = RawBackend::default();
    let store = SessionRecords::new(Unbounded(backend.clone()));
    let id = record(OffsetDateTime::now_utc()).id;
    backend.raw(id, vec![b'x'; 16_385]);
    assert_eq!(store.load(&id).await.unwrap(), None);
    assert!(!backend.contains(&id));
}

/// 写入 backend 的字节就是被计量的 record，读回得到同一份数据；键与字节里都没有 cookie 原值。
#[tokio::test]
async fn stored_bytes_are_the_measured_record_and_round_trip() {
    let backend = RawBackend::default();
    let store = SessionRecords::new(backend.clone());
    let mut current = record(OffsetDateTime::now_utc() + time::Duration::minutes(1));
    current
        .data
        .insert("counter".to_string(), serde_json::json!(7));
    store.create(&mut current).await.unwrap();
    let entries = backend.entries.lock().unwrap().clone();
    assert_eq!(entries.len(), 1);
    let (key, bytes) = entries.into_iter().next().unwrap();
    assert_eq!(key, SessionKey::of(&current.id));
    let raw = current.id.to_string();
    assert_ne!(key.to_string(), raw);
    assert!(!String::from_utf8_lossy(&bytes).contains(&raw));
    assert!(bytes.len() <= 16_384);
    let loaded = store.load(&current.id).await.unwrap().unwrap();
    assert_eq!(loaded.data, current.data);
    assert_eq!(loaded.id, current.id);
}

/// 键只认 `Display` 写出的 64 位小写十六进制，认证记录存的 `cookie_id` 能原样解析回来。
#[test]
fn a_session_key_round_trips_through_its_text_form() {
    let key = SessionKey::of(&Id::default());
    let text = key.to_string();
    assert_eq!(text.len(), 64);
    assert_eq!(text.parse::<SessionKey>(), Ok(key));
    let upper = text.to_uppercase();
    for bad in [&text[..63], upper.as_str(), "not-a-session-key"] {
        assert!(bad.parse::<SessionKey>().is_err(), "{bad}");
    }
}
