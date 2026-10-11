use super::{AuthAudit, AuthFuture, LoginPolicy, RevokeScope, StoredAuthSession};

pub(crate) mod exhausted;
mod memory;
pub(crate) mod renew;
#[cfg(feature = "storage-sql")]
mod sql;
pub(crate) mod timed;

pub use memory::MemoryAuthStore;
#[cfg(feature = "storage-sql")]
pub use sql::SqlAuthStore;

/// issue、replace、revoke 必须按 subject 串行化；load 的续期只能更新现存记录，不能重建已撤销身份。
/// 被替换或撤销的记录按 `AuthAudit` 记录操作者；持久化存储软删除并在保留期后清理。
pub trait AuthStore: Send + Sync + 'static {
    fn health(&self) -> AuthFuture<'_, ()>;
    fn issue<'a>(
        &'a self,
        session: StoredAuthSession,
        policy: LoginPolicy,
        limit: usize,
        audit: &'a AuthAudit,
    ) -> AuthFuture<'a, ()>;
    /// `current` 仍属于同一 subject 且有效时撤销它并写入 `session`，返回 true；否则不写入并返回 false。
    fn replace<'a>(
        &'a self,
        current: &'a str,
        session: StoredAuthSession,
        audit: &'a AuthAudit,
    ) -> AuthFuture<'a, bool>;
    /// cookie ID 轮换后把仍绑定 `from` 的有效记录改绑到 `to`，没有命中返回 false。
    fn rebind<'a>(
        &'a self,
        id: &'a str,
        from: &'a str,
        to: &'a str,
        now: i64,
    ) -> AuthFuture<'a, bool>;
    fn load<'a>(
        &'a self,
        id: &'a str,
        now: i64,
        touch: bool,
    ) -> AuthFuture<'a, Option<StoredAuthSession>>;
    fn list<'a>(&'a self, subject: &'a str, now: i64) -> AuthFuture<'a, Vec<StoredAuthSession>>;
    fn revoke<'a>(
        &'a self,
        subject: &'a str,
        scope: RevokeScope,
        audit: &'a AuthAudit,
    ) -> AuthFuture<'a, u64>;
    fn prune(&self, now: i64, limit: usize) -> AuthFuture<'_, u64>;
    /// 记录只在本进程内存里时为 true，N>1 下由 `fabric.allow_process_local` 的 `auth` 把关；
    /// 自定义实现的作用域框架无从知道，默认不把关。
    fn is_process_local(&self) -> bool {
        false
    }
}

/// builder 收 `impl AuthStore`；应用要保留同一个 store 的句柄时传 `Arc` 进来。
impl<T: AuthStore + ?Sized> AuthStore for std::sync::Arc<T> {
    fn health(&self) -> AuthFuture<'_, ()> {
        (**self).health()
    }
    fn issue<'a>(
        &'a self,
        session: StoredAuthSession,
        policy: LoginPolicy,
        limit: usize,
        audit: &'a AuthAudit,
    ) -> AuthFuture<'a, ()> {
        (**self).issue(session, policy, limit, audit)
    }
    fn replace<'a>(
        &'a self,
        current: &'a str,
        session: StoredAuthSession,
        audit: &'a AuthAudit,
    ) -> AuthFuture<'a, bool> {
        (**self).replace(current, session, audit)
    }
    fn rebind<'a>(
        &'a self,
        id: &'a str,
        from: &'a str,
        to: &'a str,
        now: i64,
    ) -> AuthFuture<'a, bool> {
        (**self).rebind(id, from, to, now)
    }
    fn load<'a>(
        &'a self,
        id: &'a str,
        now: i64,
        touch: bool,
    ) -> AuthFuture<'a, Option<StoredAuthSession>> {
        (**self).load(id, now, touch)
    }
    fn list<'a>(&'a self, subject: &'a str, now: i64) -> AuthFuture<'a, Vec<StoredAuthSession>> {
        (**self).list(subject, now)
    }
    fn revoke<'a>(
        &'a self,
        subject: &'a str,
        scope: RevokeScope,
        audit: &'a AuthAudit,
    ) -> AuthFuture<'a, u64> {
        (**self).revoke(subject, scope, audit)
    }
    fn prune(&self, now: i64, limit: usize) -> AuthFuture<'_, u64> {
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
