use super::{AuthAudit, AuthError, LoginPolicy, RevokeScope, StoredAuthSession};
use std::future::Future;

pub(crate) mod exhausted;
mod memory;
pub(crate) mod renew;
mod shared;
#[cfg(feature = "storage-sql")]
mod sql;
pub(crate) mod timed;

pub use memory::MemoryAuthStore;
pub use shared::SharedAuthStore;
#[cfg(feature = "storage-sql")]
pub use sql::SqlAuthStore;
#[cfg(feature = "storage-sql")]
pub(crate) use sql::{begin_detached, db_error_cause};

/// issue、replace、revoke 必须按 subject 串行化；load 的续期只能更新现存记录，不能重建已撤销身份。
/// 被替换或撤销的记录按 `AuthAudit` 记录操作者；持久化存储软删除并在保留期后清理。实现方把方法写成 `async fn`。
pub trait AuthStore: Send + Sync + 'static {
    fn health(&self) -> impl Future<Output = Result<(), AuthError>> + Send;
    fn issue(
        &self,
        session: StoredAuthSession,
        policy: LoginPolicy,
        limit: usize,
        audit: &AuthAudit,
    ) -> impl Future<Output = Result<(), AuthError>> + Send;
    /// `current` 仍属于同一 subject 且有效时撤销它并写入 `session`，返回 true；否则不写入并返回 false。
    fn replace(
        &self,
        current: &str,
        session: StoredAuthSession,
        audit: &AuthAudit,
    ) -> impl Future<Output = Result<bool, AuthError>> + Send;
    /// cookie ID 轮换后把仍绑定 `from` 的有效记录改绑到 `to`，没有命中返回 false。
    fn rebind(
        &self,
        id: &str,
        from: &str,
        to: &str,
        now: i64,
    ) -> impl Future<Output = Result<bool, AuthError>> + Send;
    fn load(
        &self,
        id: &str,
        now: i64,
        touch: bool,
    ) -> impl Future<Output = Result<Option<StoredAuthSession>, AuthError>> + Send;
    fn list(
        &self,
        subject: &str,
        now: i64,
    ) -> impl Future<Output = Result<Vec<StoredAuthSession>, AuthError>> + Send;
    fn revoke(
        &self,
        subject: &str,
        scope: RevokeScope,
        audit: &AuthAudit,
    ) -> impl Future<Output = Result<u64, AuthError>> + Send;
    fn prune(&self, now: i64, limit: usize) -> impl Future<Output = Result<u64, AuthError>> + Send;
    /// 记录只在本进程内存里时为 true，N>1 下由 `fabric.allow_process_local` 的 `auth` 把关；
    /// 自定义实现的作用域框架无从知道，默认不把关。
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

fn replaced(policy: LoginPolicy, old: &StoredAuthSession, new: &StoredAuthSession) -> bool {
    old.principal.subject == new.principal.subject
        && match policy {
            LoginPolicy::Concurrent => false,
            LoginPolicy::ReplaceDevice => old.info.device == new.info.device,
            LoginPolicy::ReplaceAll => true,
        }
}
