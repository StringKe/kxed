use super::{AuthAudit, AuthError, LoginPolicy, RevokeScope, StoredAuthSession};
use std::future::Future;

pub(crate) mod exhausted;
mod memory;
#[cfg(feature = "auth-redis")]
pub(crate) mod redis_ops;
pub(crate) mod renew;
mod shared;
#[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
mod sql;
pub(crate) mod timed;

pub use memory::MemoryAuthStore;
pub use shared::SharedAuthStore;
#[cfg(all(
    feature = "auth-oauth",
    any(feature = "auth-sql", all(feature = "auth", feature = "seaorm"))
))]
pub(crate) use sql::begin_detached;
#[cfg(any(
    all(
        feature = "auth-oauth",
        any(feature = "auth-sql", all(feature = "auth", feature = "seaorm"))
    ),
    all(test, feature = "auth-sqlite")
))]
pub(crate) use sql::db_error_cause;
#[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
#[allow(unused_imports)]
pub use sql::{AuthTables, AuthTablesError, SqlAuthStore};

/// 有状态认证记录存储后端契约：`issue`、`replace` 与 `revoke` 须按 `subject` 串行化，`load` 续期仅更新仍有效的现存记录，持久化实现按 `AuthAudit` 记录软删除并在保留期后物理清理。
pub trait AuthStore: Send + Sync + 'static {
    /// 探测存储后端连通性与结构健康。
    fn health(&self) -> impl Future<Output = Result<(), AuthError>> + Send;
    /// 按准入策略 `policy` 与单账户上限 `limit` 写入新认证记录。
    fn issue(
        &self,
        session: StoredAuthSession,
        policy: LoginPolicy,
        limit: usize,
        audit: &AuthAudit,
    ) -> impl Future<Output = Result<(), AuthError>> + Send;
    /// 当 `current` 记录仍归属同一 `subject` 且有效时原子撤销并写入 `session`，成功返回 `true`。
    fn replace(
        &self,
        current: &str,
        session: StoredAuthSession,
        audit: &AuthAudit,
    ) -> impl Future<Output = Result<bool, AuthError>> + Send;
    /// 会话 Cookie ID 轮换后将仍绑定 `from` 的有效记录原子改绑至 `to`。
    fn rebind(
        &self,
        id: &str,
        from: &str,
        to: &str,
        now: i64,
    ) -> impl Future<Output = Result<bool, AuthError>> + Send;
    /// 按记录 ID 读取有效记录；`touch` 为 `true` 时推进最近活动时间。
    fn load(
        &self,
        id: &str,
        now: i64,
        touch: bool,
    ) -> impl Future<Output = Result<Option<StoredAuthSession>, AuthError>> + Send;
    /// 列出 `subject` 在 `now` 时刻仍有效的全部认证记录。
    fn list(
        &self,
        subject: &str,
        now: i64,
    ) -> impl Future<Output = Result<Vec<StoredAuthSession>, AuthError>> + Send;
    /// 按 `scope` 撤销 `subject` 的记录并返回受影响条数。
    fn revoke(
        &self,
        subject: &str,
        scope: RevokeScope,
        audit: &AuthAudit,
    ) -> impl Future<Output = Result<u64, AuthError>> + Send;
    /// 物理删除至多 `limit` 条已过期或已过软删除保留期的记录。
    fn prune(&self, now: i64, limit: usize) -> impl Future<Output = Result<u64, AuthError>> + Send;
    /// 数据是否仅存于当前进程内存（多实例集群下受 `fabric.allow_process_local` 的 `"auth"` 面约束）。
    fn is_process_local(&self) -> bool {
        false
    }
}

/// builder 收 `impl AuthStore`；应用要保留同一个 store 的句柄时传 `Arc` 进来。
impl<T: AuthStore> AuthStore for std::sync::Arc<T> {
    fn health(&self) -> impl Future<Output = Result<(), AuthError>> + Send {
        (**self).health()
    }
    fn issue(
        &self,
        session: StoredAuthSession,
        policy: LoginPolicy,
        limit: usize,
        audit: &AuthAudit,
    ) -> impl Future<Output = Result<(), AuthError>> + Send {
        (**self).issue(session, policy, limit, audit)
    }
    fn replace(
        &self,
        current: &str,
        session: StoredAuthSession,
        audit: &AuthAudit,
    ) -> impl Future<Output = Result<bool, AuthError>> + Send {
        (**self).replace(current, session, audit)
    }
    fn rebind(
        &self,
        id: &str,
        from: &str,
        to: &str,
        now: i64,
    ) -> impl Future<Output = Result<bool, AuthError>> + Send {
        (**self).rebind(id, from, to, now)
    }
    fn load(
        &self,
        id: &str,
        now: i64,
        touch: bool,
    ) -> impl Future<Output = Result<Option<StoredAuthSession>, AuthError>> + Send {
        (**self).load(id, now, touch)
    }
    fn list(
        &self,
        subject: &str,
        now: i64,
    ) -> impl Future<Output = Result<Vec<StoredAuthSession>, AuthError>> + Send {
        (**self).list(subject, now)
    }
    fn revoke(
        &self,
        subject: &str,
        scope: RevokeScope,
        audit: &AuthAudit,
    ) -> impl Future<Output = Result<u64, AuthError>> + Send {
        (**self).revoke(subject, scope, audit)
    }
    fn prune(&self, now: i64, limit: usize) -> impl Future<Output = Result<u64, AuthError>> + Send {
        (**self).prune(now, limit)
    }
    fn is_process_local(&self) -> bool {
        (**self).is_process_local()
    }
}

pub(crate) fn replaced(
    policy: LoginPolicy,
    old: &StoredAuthSession,
    new: &StoredAuthSession,
) -> bool {
    old.principal.subject == new.principal.subject
        && match policy {
            LoginPolicy::Concurrent | LoginPolicy::EvictOldest { .. } => false,
            LoginPolicy::ReplaceDevice => old.info.device == new.info.device,
            LoginPolicy::ReplaceAll => true,
        }
}

/// 当活跃数达到或超过 `limit` 时，按 `(created_at_ms ASC, id ASC)` 选出应原子淘汰的最旧记录 ID。
pub(crate) fn evict_oldest_ids(mut active: Vec<(i64, String)>, limit: usize) -> Vec<String> {
    if active.len() < limit {
        return Vec::new();
    }
    let evict_count = active.len() + 1 - limit;
    active.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    active
        .into_iter()
        .take(evict_count)
        .map(|(_, id)| id)
        .collect()
}

/// 计算 `last_seen_at` 写回的最小节流间隔（秒）：`min(60, (idle_secs / 10).max(1))`。
#[cfg_attr(
    not(any(feature = "auth-sql", feature = "auth-redis")),
    allow(dead_code)
)]
pub(crate) fn touch_interval_secs(idle_secs: u64) -> i64 {
    (idle_secs / 10).clamp(1, 60) as i64
}

#[cfg_attr(
    not(any(feature = "auth-sql", feature = "auth-redis")),
    allow(dead_code)
)]
pub(crate) fn should_touch(info: &super::AuthSessionInfo, now: i64) -> bool {
    now.saturating_sub(info.last_seen_at) >= touch_interval_secs(info.idle_secs)
}
