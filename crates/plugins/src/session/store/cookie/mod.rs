pub(crate) mod cipher;
mod layer;

use self::cipher::{CookiePayload, CookieSessionCipher, SealError, build_set_cookie};
use crate::session::config::cookie::CookieSpec;
use crate::session::cookie_keys::CookieSessionKeys;
use crate::session::error::RECORD_TOO_LARGE_PREFIX;
use crate::session::layer::InstalledStore;
use crate::session::metrics::EvictionCounters;
use crate::session::store::RecordLimits;
use crate::session::{
    LoadedRecord, SessionBackend, SessionClass, SessionConfig, SessionKey, SessionMetrics,
    SessionReader, SessionRecords, StoredRecord,
};
use kxed_core::http::HeaderValue;
use kxed_core::plugin::{PluginError, PluginResult};
use std::sync::{Arc, Mutex, PoisonError};
use time::OffsetDateTime;
use tower_sessions_core::session::{Id, Record};
use tower_sessions_core::session_store::{self, Error as StoreError};
use tower_sessions_core::{Expiry, SessionStore};

/// 供 `SessionReader` 与 `Leases::of` 使用的轻量后端标识；Cookie 模式无服务端存储，不支持服务端回读、单点吊销与租约锁。
/// 需先检查 [`SessionReader::supports_server_lookup`]；为兼容既有轮换清理与回读路径并避免误报后端错误，`load` 返 `Missing`、`delete` 返 `Ok(())`。
#[derive(Clone, Debug, Default)]
pub(crate) struct CookieSessionStore;

#[cfg(feature = "auth-session")]
pub(crate) struct VerifiedCookie {
    pub(crate) key: String,
    pub(crate) expires_at: i64,
}

impl SessionBackend for CookieSessionStore {
    async fn create(
        &self,
        _key: SessionKey,
        _record: &StoredRecord,
    ) -> session_store::Result<bool> {
        Err(cookie_store_unsupported())
    }

    async fn save(&self, _key: SessionKey, _record: &StoredRecord) -> session_store::Result<()> {
        Err(cookie_store_unsupported())
    }

    async fn load(
        &self,
        _key: SessionKey,
        _max_bytes: usize,
    ) -> session_store::Result<LoadedRecord> {
        Ok(LoadedRecord::Missing)
    }

    async fn delete(&self, _key: SessionKey) -> session_store::Result<()> {
        Ok(())
    }

    fn supports_server_lookup(&self) -> bool {
        false
    }
}

fn cookie_store_unsupported() -> StoreError {
    StoreError::Backend(
        "cookie session backend stores state in encrypted client cookies".to_owned(),
    )
}

pub(crate) fn build_cookie_transform(
    config: &SessionConfig,
    base_cookie: CookieSpec,
    max_record_bytes: usize,
    keys: CookieSessionKeys,
) -> PluginResult<InstalledStore> {
    let metrics = SessionMetrics::new(EvictionCounters::default());
    let limits = config.record_limits_with_max(max_record_bytes);
    let store = SessionRecords::configured(CookieSessionStore, limits, metrics.clone());
    let handle = SessionReader::new(store.clone());
    let leases = crate::session::lock::Leases::of(&store);
    let expiry = config
        .expiry
        .into_tower()
        .map_err(|error| PluginError::message(error.to_string()))?;
    let cipher = Arc::new(CookieSessionCipher::new(keys));
    let template = layer::CookieTemplate {
        cipher,
        limits,
        metrics: metrics.clone(),
        expiry,
        always_save: config.always_save,
        base_cookie,
        leases,
    };
    Ok(InstalledStore {
        transform: Box::new(move |graphs| layer::around(graphs, template)),
        handle,
        metrics,
    })
}

pub(crate) struct RequestSlot {
    initial_id: Option<Id>,
    spec: CookieSpec,
    cipher: Arc<CookieSessionCipher>,
    limits: RecordLimits,
    default_expiry: Expiry,
    metrics: SessionMetrics,
    state: Mutex<SlotState>,
}

struct SlotState {
    loaded: Option<Record>,
    created_at: Option<i64>,
    sealed_token: Option<String>,
    sealed_expiry: Option<OffsetDateTime>,
    was_loaded: bool,
    deleted: bool,
}

impl RequestSlot {
    pub(crate) fn new(
        spec: CookieSpec,
        cipher: Arc<CookieSessionCipher>,
        limits: RecordLimits,
        default_expiry: Expiry,
        metrics: SessionMetrics,
        initial: Option<CookiePayload>,
    ) -> Arc<Self> {
        let (loaded, created_at) = match initial {
            Some(payload) => {
                let expiry_date = OffsetDateTime::from_unix_timestamp(payload.exp)
                    .unwrap_or_else(|_| OffsetDateTime::now_utc());
                let record = Record {
                    id: payload.id,
                    data: payload.data,
                    expiry_date,
                };
                (Some(record), Some(payload.created))
            }
            None => (None, None),
        };
        Arc::new(Self {
            initial_id: loaded.as_ref().map(|record| record.id),
            spec,
            cipher,
            limits,
            default_expiry,
            metrics,
            state: Mutex::new(SlotState {
                loaded,
                created_at,
                sealed_token: None,
                sealed_expiry: None,
                was_loaded: false,
                deleted: false,
            }),
        })
    }

    pub(crate) fn was_loaded(&self) -> bool {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .was_loaded
    }

    pub(crate) fn is_deleted(&self) -> bool {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .deleted
    }

    pub(crate) fn loaded_record(&self) -> Option<Record> {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .loaded
            .clone()
    }

    pub(crate) fn take_sealed_header(
        &self,
        expiry: Option<Expiry>,
        rotation_only: bool,
    ) -> Result<Option<HeaderValue>, StoreError> {
        let (token, effective_expiry) = {
            let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            if rotation_only
                && !state.loaded.as_ref().is_some_and(|record| {
                    Some(record.id) != self.initial_id
                        && SessionClass::of(record) == SessionClass::Authenticated
                })
            {
                return Ok(None);
            }
            let Some(token) = state.sealed_token.take() else {
                return Ok(None);
            };
            let cookie_expiry = match (expiry, state.sealed_expiry) {
                (Some(Expiry::OnSessionEnd), _) => Some(Expiry::OnSessionEnd),
                (Some(Expiry::AtDateTime(at)), Some(capped)) => {
                    Some(Expiry::AtDateTime(at.min(capped)))
                }
                (Some(Expiry::OnInactivity(dur)), Some(capped)) => {
                    let now = OffsetDateTime::now_utc();
                    let remaining = (capped - now).max(time::Duration::ZERO);
                    Some(Expiry::OnInactivity(dur.min(remaining)))
                }
                (other, _) => other,
            };
            (token, cookie_expiry)
        };
        build_set_cookie(&self.spec, token, effective_expiry)
            .map(Some)
            .map_err(|error| self.map_seal_error(error))
    }

    pub(crate) fn seal_record(&self, record: &Record, is_new: bool) -> session_store::Result<()> {
        let now = OffsetDateTime::now_utc();
        let class = SessionClass::of(record);
        let expiry = match class {
            SessionClass::Authenticated => record.expiry_date,
            SessionClass::Anonymous => record
                .expiry_date
                .min(now.saturating_add(self.limits.anonymous_ttl)),
        };
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let created = if is_new {
            now.unix_timestamp()
        } else {
            state.created_at.unwrap_or_else(|| now.unix_timestamp())
        };
        let payload = CookiePayload::new(
            record.id,
            expiry.unix_timestamp(),
            created,
            record.data.clone(),
        );
        let token = self
            .cipher
            .seal(&self.spec.name, &payload, self.limits.max_record_bytes)
            .map_err(|error| self.map_seal_error(error))?;
        let preview_expiry = match self.default_expiry {
            Expiry::OnSessionEnd => Some(Expiry::OnSessionEnd),
            _ => Some(Expiry::AtDateTime(expiry)),
        };
        build_set_cookie(&self.spec, token.clone(), preview_expiry)
            .map_err(|error| self.map_seal_error(error))?;
        state.created_at = Some(created);
        state.loaded = Some(Record {
            id: record.id,
            data: record.data.clone(),
            expiry_date: expiry,
        });
        state.sealed_token = Some(token);
        state.sealed_expiry = Some(expiry);
        state.deleted = false;
        Ok(())
    }

    fn map_seal_error(&self, error: SealError) -> StoreError {
        match error {
            SealError::TooLarge => {
                self.metrics.record_reject(false);
                StoreError::Encode(format!(
                    "{RECORD_TOO_LARGE_PREFIX}cookie size limit (max_record_bytes={}, cookie max=4096)",
                    self.limits.max_record_bytes
                ))
            }
            SealError::Crypto(message) => StoreError::Encode(message),
        }
    }
}

#[derive(Clone)]
pub(crate) struct CookieSlotStore(pub(crate) Arc<RequestSlot>);

impl std::fmt::Debug for CookieSlotStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CookieSlotStore").finish()
    }
}

#[async_trait::async_trait]
impl SessionStore for CookieSlotStore {
    async fn create(&self, record: &mut Record) -> session_store::Result<()> {
        self.0.seal_record(record, true)
    }

    async fn save(&self, record: &Record) -> session_store::Result<()> {
        self.0.seal_record(record, false)
    }

    async fn load(&self, session_id: &Id) -> session_store::Result<Option<Record>> {
        let mut state = self.0.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.was_loaded = true;
        if state.deleted {
            return Ok(None);
        }
        Ok(state
            .loaded
            .as_ref()
            .filter(|record| record.id == *session_id)
            .cloned())
    }

    async fn delete(&self, session_id: &Id) -> session_store::Result<()> {
        if crate::session::layer::rotation::defer_delete(session_id) {
            return Ok(());
        }
        let mut state = self.0.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.loaded = None;
        state.sealed_token = None;
        state.sealed_expiry = None;
        state.deleted = true;
        Ok(())
    }
}
