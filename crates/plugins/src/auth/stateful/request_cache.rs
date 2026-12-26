//! HTTP 请求作用域内的已校验认证记录缓存，消除单次请求内重复查询 `kxed_auth_records` 与 `kxed_session_records`。
//! 任意认证存储写操作或会话绑定变更立即清空当前请求缓存，避免写后读到陈旧记录；无请求作用域时自动退化为透传。

#[cfg(feature = "livecell-fly")]
use super::AuthSessionInfo;
use super::{AuthKind, StoredAuthSession};
use kxed_core::GuardName;
#[cfg(all(test, feature = "livecell-fly"))]
use parking_lot::Mutex;
#[cfg(all(test, feature = "livecell-fly"))]
use std::future::Future;
#[cfg(all(test, feature = "livecell-fly"))]
use std::sync::Arc;

#[derive(Clone)]
pub(crate) struct CachedSession {
    pub(crate) record: StoredAuthSession,
    pub(crate) cookie_verified: bool,
    pub(crate) touched: bool,
}

#[derive(Default)]
pub(crate) struct AuthRequestCache {
    entries: Vec<(GuardName, CachedSession)>,
}

impl AuthRequestCache {
    pub(crate) fn clear(&mut self) {
        self.entries.clear();
    }
}

/// 在当前异步任务上开启请求级认证缓存作用域，随请求 future 结束自动释放。
#[cfg(all(test, feature = "livecell-fly"))]
pub(crate) fn scope<F: Future>(future: F) -> impl Future<Output = F::Output> {
    crate::auth::turn_caches::scope_with(
        |caches| {
            caches.request = Arc::new(Mutex::new(AuthRequestCache::default()));
        },
        future,
    )
}

pub(crate) fn get(guard: &GuardName, id: &str) -> Option<CachedSession> {
    let cache = crate::auth::turn_caches::current_request()?;
    cache
        .lock()
        .entries
        .iter()
        .find(|(g, entry)| g == guard && entry.record.info.id == id)
        .map(|(_, entry)| entry.clone())
}

pub(crate) fn insert(guard: &GuardName, cached: CachedSession) {
    if let Some(cache) = crate::auth::turn_caches::current_request() {
        let mut guard_cache = cache.lock();
        if let Some((_, existing)) = guard_cache
            .entries
            .iter_mut()
            .find(|(g, entry)| g == guard && entry.record.info.id == cached.record.info.id)
        {
            existing.record = cached.record;
            existing.cookie_verified |= cached.cookie_verified;
            existing.touched |= cached.touched;
        } else {
            guard_cache.entries.push((guard.clone(), cached));
        }
    }
}

/// 认证记录写入、撤销、轮换或会话解绑时立即清空当前请求缓存。
pub(crate) fn invalidate() {
    if let Some(cache) = crate::auth::turn_caches::current_request() {
        cache.lock().clear();
    }
    #[cfg(feature = "livecell")]
    crate::livecell::viewer_identity::invalidate();
}

/// 命中已通过完整校验（含 `AuthKind::Session` 的 Cookie 绑定核验）的缓存记录。
pub(crate) fn get_valid(guard: &GuardName, id: &str, touch: bool) -> Option<StoredAuthSession> {
    let cached = get(guard, id)?;
    if touch && !cached.touched {
        return None;
    }
    if cached.record.info.kind == AuthKind::Session && !cached.cookie_verified {
        return None;
    }
    Some(cached.record)
}

/// 命中仅需核对存储与 validator 的缓存记录摘要（供 `session_in_store` 复用）。
#[cfg(feature = "livecell-fly")]
pub(crate) fn get_store_info(guard: &GuardName, id: &str) -> Option<AuthSessionInfo> {
    get(guard, id).map(|cached| cached.record.info)
}

pub(crate) fn record_valid(guard: &GuardName, record: &StoredAuthSession, touch: bool) {
    insert(
        guard,
        CachedSession {
            record: record.clone(),
            cookie_verified: record.info.kind == AuthKind::Session,
            touched: touch,
        },
    );
}

#[cfg(feature = "livecell-fly")]
pub(crate) fn record_store(guard: &GuardName, record: &StoredAuthSession) {
    insert(
        guard,
        CachedSession {
            record: record.clone(),
            cookie_verified: false,
            touched: false,
        },
    );
}
