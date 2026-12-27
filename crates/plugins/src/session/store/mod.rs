pub(crate) mod backend;
pub(crate) mod cookie;
pub(crate) mod memory;
pub(crate) mod reader;
#[cfg(feature = "session-redis")]
pub(crate) mod redis;
pub(crate) mod select;
#[cfg(any(feature = "session-sql", all(feature = "session", feature = "seaorm")))]
pub(crate) mod sql;

use self::backend::ErasedBackend;
use crate::session::config::{
    DEFAULT_ANONYMOUS_TTL, DEFAULT_BACKEND_TIMEOUT, DEFAULT_MAX_RECORD_BYTES, lifetime,
};
use crate::session::{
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
use tower_sessions_core::SessionStore;
use tower_sessions_core::session::{Id, Record};
use tower_sessions_core::session_store::{self, Error};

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

/// 将字节级 [`SessionBackend`] 适配为 [`SessionStore`]，统一执行记录大小门禁、匿名会话存活期裁剪与后端调用超时控制。
#[derive(Clone, Debug)]
pub struct SessionRecords {
    backend: Arc<dyn ErasedBackend>,
    limits: RecordLimits,
    metrics: SessionMetrics,
}

impl SessionRecords {
    /// 以默认的 `session.max_record_bytes`、`session.anonymous.ttl` 与 `session.backend_timeout` 包装后端。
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

    /// 统计后端错误与超时并按 `backend_timeout` 截断挂起调用，使请求快速返回 503。
    async fn call<T>(
        &self,
        operation: SessionBackendOperation,
        call: impl Future<Output = session_store::Result<T>>,
    ) -> session_store::Result<T> {
        let started = std::time::Instant::now();
        let result = match tokio::time::timeout(self.limits.backend_timeout, call).await {
            Ok(result) => result,
            Err(_) => {
                self.metrics.backend_error(operation);
                crate::session::layer::failure::note(operation, "timeout");
                crate::session::trace::record_store_op(operation.as_str(), started, true);
                return Err(Error::Backend(format!(
                    "session backend {} timed out",
                    operation.as_str()
                )));
            }
        };
        if let Err(error) = &result {
            self.metrics.backend_error(operation);
            crate::session::layer::failure::note(
                operation,
                crate::session::layer::failure::kind(error),
            );
        }
        crate::session::trace::record_store_op(operation.as_str(), started, result.is_err());
        result
    }

    /// 立即删除指定会话记录，绕过 [`crate::session::cycle_id_keep_old`] 的延迟删除作用域。
    pub(crate) async fn remove(&self, session_id: &Id) -> session_store::Result<()> {
        self.remove_key(SessionKey::of(session_id)).await
    }

    async fn remove_key(&self, key: SessionKey) -> session_store::Result<()> {
        let deleted = ErasedBackend::delete(&*self.backend, key);
        self.call(SessionBackendOperation::Delete, deleted).await
    }

    /// 按存储键读取并解码记录；超限或损坏记录立即删除并视作不存在，避免脏 Cookie 持续阻塞后续登录。
    pub(crate) async fn load_key(&self, key: SessionKey) -> session_store::Result<Option<Record>> {
        let max_bytes = self.limits.max_record_bytes;
        let loaded = ErasedBackend::load(&*self.backend, key, max_bytes);
        let bytes = match self.call(SessionBackendOperation::Load, loaded).await? {
            LoadedRecord::Missing => return Ok(None),
            LoadedRecord::Encoded(bytes) if bytes.len() <= max_bytes => bytes,
            LoadedRecord::Oversized | LoadedRecord::Encoded(_) => {
                self.metrics.record_reject(true);
                return self.remove_key(key).await.map(|()| None);
            }
        };
        match serde_json::from_slice(&bytes) {
            Ok(record) => Ok(Some(record)),
            Err(error) => {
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

    /// 运维计数不受单次请求的 `session.backend_timeout` 限制，允许大键空间完成全量扫描。
    pub(crate) async fn count(&self) -> session_store::Result<Option<u64>> {
        ErasedBackend::count(&*self.backend).await
    }

    pub(crate) fn backend_kind(&self) -> &'static str {
        self.backend.kind()
    }

    /// 返回底层后端是否支持服务端按 [`SessionKey`] 回读与单点吊销（Cookie 后端返回 `false`）。
    pub fn supports_server_lookup(&self) -> bool {
        self.backend.supports_server_lookup()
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

    /// 读取或清理失败后记录该会话在本请求内已失败，后续提取器跳过重复访问后端。
    async fn load(&self, session_id: &Id) -> session_store::Result<Option<Record>> {
        if crate::session::layer::failure::load_failed_before(session_id) {
            return Err(Error::Backend(
                "session backend load already failed in this request".to_owned(),
            ));
        }
        let loaded = self.load_key(SessionKey::of(session_id)).await;
        if loaded.is_err() {
            crate::session::layer::failure::note_load_failure(session_id);
        } else if let Ok(ref maybe_record) = loaded {
            let info = match maybe_record {
                Some(rec) => LoadedSession {
                    loaded: true,
                    expiry_date: Some(rec.expiry_date),
                    authenticated: SessionClass::of(rec) == SessionClass::Authenticated,
                },
                None => LoadedSession {
                    loaded: true,
                    expiry_date: None,
                    authenticated: false,
                },
            };
            let _ = LOADED.try_with(|slot| slot.set(info));
        }
        Ok(loaded?.map(|mut record| {
            record.id = *session_id;
            record
        }))
    }

    async fn delete(&self, session_id: &Id) -> session_store::Result<()> {
        if crate::session::layer::rotation::defer_delete(session_id) {
            return Ok(());
        }
        self.remove(session_id).await
    }
}

#[derive(Clone, Copy, Default)]
pub(crate) struct LoadedSession {
    pub(crate) loaded: bool,
    pub(crate) expiry_date: Option<OffsetDateTime>,
    pub(crate) authenticated: bool,
}

tokio::task_local! {
    /// 当前请求是否已从存储后端加载过会话记录及其到期快照。
    static LOADED: Cell<LoadedSession>;
}

pub(crate) fn track_loads<F: Future>(request: F) -> impl Future<Output = F::Output> {
    LOADED.scope(Cell::new(LoadedSession::default()), request)
}

pub(crate) fn loaded() -> bool {
    LOADED.try_with(Cell::get).is_ok_and(|s| s.loaded)
}

pub(crate) fn loaded_session() -> LoadedSession {
    LOADED.try_with(Cell::get).unwrap_or_default()
}

/// 落库字节里的 `id` 固定写 0，避免保存 Cookie 明文 ID；读出时由调用方回填。
const UNSTORED_ID: Id = Id(0);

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
