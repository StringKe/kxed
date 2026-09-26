use crate::SessionMetrics;
use std::io::{self, Write};
use std::sync::Arc;
use tower_sessions::session::{Id, Record};
use tower_sessions::session_store::{self, Error};
use tower_sessions::SessionStore;

#[derive(Debug)]
pub(crate) struct BoundedStore<Store> {
    inner: Arc<Store>,
    max_record_bytes: usize,
    metrics: SessionMetrics,
}

impl<Store> BoundedStore<Store> {
    pub(crate) fn new(inner: Store, max_record_bytes: usize, metrics: SessionMetrics) -> Self {
        Self {
            inner: Arc::new(inner),
            max_record_bytes,
            metrics,
        }
    }

    fn ensure_record_size(&self, record: &Record, loading: bool) -> session_store::Result<()> {
        let result = ensure_record_size(record, self.max_record_bytes, loading);
        if result.is_err() {
            self.metrics.record_reject(loading);
        }
        result
    }
}

impl<Store> Clone for BoundedStore<Store> {
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
            max_record_bytes: self.max_record_bytes,
            metrics: self.metrics.clone(),
        }
    }
}

#[async_trait::async_trait]
impl<Store> SessionStore for BoundedStore<Store>
where
    Store: SessionStore,
{
    async fn create(&self, record: &mut Record) -> session_store::Result<()> {
        self.ensure_record_size(record, false)?;
        self.inner.create(record).await
    }

    async fn save(&self, record: &Record) -> session_store::Result<()> {
        self.ensure_record_size(record, false)?;
        self.inner.save(record).await
    }

    async fn load(&self, session_id: &Id) -> session_store::Result<Option<Record>> {
        let Some(record) = self.inner.load(session_id).await? else {
            return Ok(None);
        };
        if self.ensure_record_size(&record, true).is_ok() {
            return Ok(Some(record));
        }
        // 返回 Err 会让该 cookie 在 record 到期前每次读写都失败且无法重新登录；删除后按不存在处理，由 tower-sessions 换发新 id。
        self.inner.delete(session_id).await?;
        Ok(None)
    }

    async fn delete(&self, session_id: &Id) -> session_store::Result<()> {
        self.inner.delete(session_id).await
    }
}

fn ensure_record_size(
    record: &Record,
    max_bytes: usize,
    decoding: bool,
) -> session_store::Result<()> {
    let mut writer = LimitWriter::new(max_bytes);
    if serde_json::to_writer(&mut writer, record).is_ok() {
        return Ok(());
    }
    let message = format!("session record exceeds the configured {max_bytes} byte boundary");
    if decoding {
        Err(Error::Decode(message))
    } else {
        Err(Error::Encode(message))
    }
}

struct LimitWriter {
    written: usize,
    limit: usize,
}

impl LimitWriter {
    fn new(limit: usize) -> Self {
        Self { written: 0, limit }
    }
}

impl Write for LimitWriter {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        if buffer.len() > self.limit.saturating_sub(self.written) {
            return Err(io::Error::other("session record boundary exceeded"));
        }
        self.written += buffer.len();
        Ok(buffer.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(all(test, feature = "memory-store"))]
mod tests {
    use super::*;
    use crate::MokaStore;
    use crate::SessionPlugin;
    use axum::body::Body;
    use axum::extract::Request;
    use axum::routing::get;
    use axum::Router;
    use kxed_core::testing::PluginHarness;
    use tower::ServiceExt;
    use tower_sessions::Session;

    #[derive(Debug)]
    struct NonCloneStore(BoundedStore<MokaStore>);

    #[async_trait::async_trait]
    impl SessionStore for NonCloneStore {
        async fn create(&self, record: &mut Record) -> session_store::Result<()> {
            self.0.create(record).await
        }

        async fn save(&self, record: &Record) -> session_store::Result<()> {
            self.0.save(record).await
        }

        async fn load(&self, session_id: &Id) -> session_store::Result<Option<Record>> {
            self.0.load(session_id).await
        }

        async fn delete(&self, session_id: &Id) -> session_store::Result<()> {
            self.0.delete(session_id).await
        }
    }

    async fn counter(session: Session) -> String {
        let count = session.get::<u8>("count").await.unwrap().unwrap_or(0);
        session.insert("count", count + 1).await.unwrap();
        count.to_string()
    }

    async fn oversized(session: Session) {
        session.insert("blob", "x".repeat(512)).await.unwrap();
    }

    #[tokio::test]
    async fn plugin_accepts_a_non_clone_custom_store_and_bounds_its_records() {
        let metrics = SessionMetrics::new(Default::default());
        let store = NonCloneStore(BoundedStore::new(MokaStore::new(Some(4)), 16_384, metrics));
        let router = Router::new().route("/", get(counter));
        let mut running = PluginHarness::new()
            .plugin(SessionPlugin::with_store(store))
            .boot_http(router, None)
            .await
            .unwrap();
        let request = Request::builder().uri("/").body(Body::empty()).unwrap();
        let response = running.http().unwrap().oneshot(request).await.unwrap();
        assert_eq!(response.status(), axum::http::StatusCode::OK);
        running.shutdown().await.unwrap();

        let metrics = SessionMetrics::new(Default::default());
        let store = NonCloneStore(BoundedStore::new(MokaStore::new(Some(4)), 16_384, metrics));
        let router = Router::new().route("/", get(oversized));
        let mut running = PluginHarness::new()
            .config_override("session.max_record_bytes", 256)
            .plugin(SessionPlugin::with_store(store))
            .boot_http(router, None)
            .await
            .unwrap();
        let request = Request::builder().uri("/").body(Body::empty()).unwrap();
        let response = running.http().unwrap().oneshot(request).await.unwrap();
        assert_eq!(
            response.status(),
            axum::http::StatusCode::INTERNAL_SERVER_ERROR
        );
        running.shutdown().await.unwrap();
    }
}
