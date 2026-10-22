use crate::backend::ErasedBackend;
use crate::config::{
    lifetime, DEFAULT_ANONYMOUS_TTL, DEFAULT_BACKEND_TIMEOUT, DEFAULT_MAX_RECORD_BYTES,
};
use crate::{
    LoadedRecord, SessionBackend, SessionBackendOperation, SessionClass, SessionKey,
    SessionMetrics, StoredRecord,
};
use serde::Serialize;
use serde_json::Value;
use std::cell::Cell;
use std::collections::HashMap;
use std::future::Future;
use std::io::{self, Write};
use std::sync::Arc;
use time::{Duration, OffsetDateTime};
use tower_sessions::session::{Id, Record};
use tower_sessions::session_store::{self, Error};
use tower_sessions::SessionStore;

#[derive(Clone, Copy, Debug)]
pub(crate) struct RecordLimits {
    pub(crate) max_record_bytes: usize,
    pub(crate) anonymous_ttl: Duration,
    pub(crate) backend_timeout: std::time::Duration,
}

impl Default for RecordLimits {
    fn default() -> Self {
        Self {
            max_record_bytes: DEFAULT_MAX_RECORD_BYTES,
            anonymous_ttl: lifetime(DEFAULT_ANONYMOUS_TTL),
            backend_timeout: DEFAULT_BACKEND_TIMEOUT,
        }
    }
}

/// 把字节级 `SessionBackend` 适配成 Tower Sessions 的 `SessionStore`：编码时检查大小并按登录标记分池，
/// 读取时先由 backend 按原始字节长度拒绝超限记录，再解码。
#[derive(Clone, Debug)]
pub struct SessionRecords {
    backend: Arc<dyn ErasedBackend>,
    limits: RecordLimits,
    metrics: SessionMetrics,
}

impl SessionRecords {
    /// 使用 `session.max_record_bytes` 与 `session.anonymous.ttl` 的默认值；plugin 按配置另行构造。
    pub fn new(backend: impl SessionBackend) -> Self {
        Self::configured(backend, RecordLimits::default(), SessionMetrics::default())
    }

    pub(crate) fn configured(
        backend: impl SessionBackend,
        limits: RecordLimits,
        metrics: SessionMetrics,
    ) -> Self {
        Self {
            backend: Arc::new(backend),
            limits,
            metrics,
        }
    }

    fn encode(&self, record: &Record) -> session_store::Result<StoredRecord> {
        let class = SessionClass::of(record);
        let expiry = match class {
            SessionClass::Authenticated => record.expiry_date,
            SessionClass::Anonymous => record
                .expiry_date
                .min(OffsetDateTime::now_utc().saturating_add(self.limits.anonymous_ttl)),
        };
        let view = RecordView {
            id: &UNSTORED_ID,
            data: &record.data,
            expiry_date: expiry,
        };
        let mut writer = LimitWriter::new(self.limits.max_record_bytes);
        if serde_json::to_writer(&mut writer, &view).is_err() {
            self.metrics.record_reject(false);
            return Err(Error::Encode(format!(
                "session record exceeds the configured {} byte boundary",
                self.limits.max_record_bytes
            )));
        }
        Ok(StoredRecord {
            bytes: writer.buffer,
            expiry,
            class,
        })
    }

    /// 只统计 backend 返回的错误与超时；编码与大小拒绝是请求本身的问题，另有计数。
    /// 超时同样是 backend 不可用，请求因此得到 503 而不是一直挂起。
    async fn call<T>(
        &self,
        operation: SessionBackendOperation,
        call: impl Future<Output = session_store::Result<T>>,
    ) -> session_store::Result<T> {
        let result = match tokio::time::timeout(self.limits.backend_timeout, call).await {
            Ok(result) => result,
            Err(_) => {
                self.metrics.backend_error(operation);
                crate::failure::note(operation, "timeout");
                return Err(Error::Backend(format!(
                    "session backend {} timed out",
                    operation.as_str()
                )));
            }
        };
        if let Err(error) = &result {
            self.metrics.backend_error(operation);
            crate::failure::note(operation, crate::failure::kind(error));
        }
        result
    }

    /// 不受推迟删除影响：`cycle_id` 读取旧记录时清掉的超限或损坏记录不能留在存储里。
    pub(crate) async fn remove(&self, session_id: &Id) -> session_store::Result<()> {
        self.remove_key(SessionKey::of(session_id)).await
    }

    async fn remove_key(&self, key: SessionKey) -> session_store::Result<()> {
        let deleted = ErasedBackend::delete(&*self.backend, key);
        self.call(SessionBackendOperation::Delete, deleted).await
    }

    /// 按键读出并解码；超限或无法解码的记录删除后按不存在处理。返回的 record 不带 id，由调用方填写。
    pub(crate) async fn load_key(&self, key: SessionKey) -> session_store::Result<Option<Record>> {
        let max_bytes = self.limits.max_record_bytes;
        let loaded = ErasedBackend::load(&*self.backend, key, max_bytes);
        let bytes = match self.call(SessionBackendOperation::Load, loaded).await? {
            LoadedRecord::Missing => return Ok(None),
            LoadedRecord::Encoded(bytes) if bytes.len() <= max_bytes => bytes,
            LoadedRecord::Oversized | LoadedRecord::Encoded(_) => {
                self.metrics.record_reject(true);
                // 返回 Err 会让该 cookie 在 record 到期前每次读写都失败且无法重新登录；删除后按不存在处理，由 tower-sessions 换发新 id。
                return self.remove_key(key).await.map(|()| None);
            }
        };
        match serde_json::from_slice(&bytes) {
            Ok(record) => Ok(Some(record)),
            Err(error) => {
                // 与超限记录同理：解码失败是数据问题而非存储不可用，返回 Err 会让该 cookie 一直 503。日志只带错误类别与位置，不含记录内容。
                tracing::warn!(
                    line = error.line(),
                    column = error.column(),
                    class = ?error.classify(),
                    "session record cannot be decoded, treating it as absent"
                );
                self.remove_key(key).await.map(|()| None)
            }
        }
    }

    /// 计数不受 `session.backend_timeout` 约束：Redis 的 SCAN 随键数增长，运维命令要能数完。
    pub(crate) async fn count(&self) -> session_store::Result<Option<u64>> {
        ErasedBackend::count(&*self.backend).await
    }

    pub(crate) fn backend_kind(&self) -> &'static str {
        self.backend.kind()
    }

    pub(crate) fn supports_lease(&self) -> bool {
        self.backend.supports_lease()
    }

    pub(crate) async fn try_lease(
        &self,
        key: SessionKey,
        owner: u128,
        lease_duration: std::time::Duration,
    ) -> session_store::Result<bool> {
        let leased = self.backend.try_lease(key, owner, lease_duration);
        self.call(SessionBackendOperation::Lease, leased).await
    }

    pub(crate) async fn release_lease(
        &self,
        key: SessionKey,
        owner: u128,
    ) -> session_store::Result<()> {
        let released = self.backend.release_lease(key, owner);
        self.call(SessionBackendOperation::Release, released).await
    }
}

#[async_trait::async_trait]
impl SessionStore for SessionRecords {
    async fn create(&self, record: &mut Record) -> session_store::Result<()> {
        loop {
            let stored = self.encode(record)?;
            let created =
                ErasedBackend::create(&*self.backend, SessionKey::of(&record.id), &stored);
            if self.call(SessionBackendOperation::Create, created).await? {
                return Ok(());
            }
            record.id = Id::default();
        }
    }

    async fn save(&self, record: &Record) -> session_store::Result<()> {
        let stored = self.encode(record)?;
        let saved = ErasedBackend::save(&*self.backend, SessionKey::of(&record.id), &stored);
        self.call(SessionBackendOperation::Save, saved).await
    }

    /// 读取或清理失败都记为本次请求里该 id 的 load 失败，其余 guard 不再重读重删。
    async fn load(&self, session_id: &Id) -> session_store::Result<Option<Record>> {
        if crate::failure::load_failed_before(session_id) {
            return Err(Error::Backend(
                "session backend load already failed in this request".to_owned(),
            ));
        }
        let loaded = self.load_key(SessionKey::of(session_id)).await;
        if loaded.is_err() {
            crate::failure::note_load_failure(session_id);
        } else {
            let _ = LOADED.try_with(|loaded| loaded.set(true));
        }
        Ok(loaded?.map(|mut record| {
            record.id = *session_id;
            record
        }))
    }

    async fn delete(&self, session_id: &Id) -> session_store::Result<()> {
        if crate::rotation::defer_delete(session_id) {
            return Ok(());
        }
        self.remove(session_id).await
    }
}

tokio::task_local! {
    /// 本次请求是否从 backend 载入过 cookie 对应的 record；tower-sessions 不公开载入状态。
    static LOADED: Cell<bool>;
}

/// 在请求范围内记下是否载入过 record，`loaded` 只在这个范围里读得到。
pub(crate) fn track_loads<F: Future>(request: F) -> impl Future<Output = F::Output> {
    LOADED.scope(Cell::new(false), request)
}

pub(crate) fn loaded() -> bool {
    LOADED.try_with(Cell::get).unwrap_or(false)
}

/// 存储字节里的 `id` 固定为 0：cookie 原值不落库，读出时由调用方填回。
const UNSTORED_ID: Id = Id(0);

/// 字段名与类型和 `Record` 一致，存储字节可以直接解码回 `Record`；匿名记录的到期时间在这里收紧。
#[derive(Serialize)]
struct RecordView<'a> {
    id: &'a Id,
    data: &'a HashMap<String, Value>,
    expiry_date: OffsetDateTime,
}

struct LimitWriter {
    buffer: Vec<u8>,
    limit: usize,
}

impl LimitWriter {
    fn new(limit: usize) -> Self {
        Self {
            buffer: Vec::new(),
            limit,
        }
    }
}

impl Write for LimitWriter {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        if buffer.len() > self.limit.saturating_sub(self.buffer.len()) {
            return Err(io::Error::other("session record boundary exceeded"));
        }
        self.buffer.extend_from_slice(buffer);
        Ok(buffer.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
