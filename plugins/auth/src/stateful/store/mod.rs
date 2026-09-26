use super::{AuthFuture, LoginPolicy, RevokeScope, StoredAuthSession};

mod memory;
#[cfg(feature = "storage-sql")]
mod sql;
pub(crate) mod timed;

pub use memory::MemoryAuthStore;
#[cfg(feature = "storage-sql")]
pub use sql::SqlAuthStore;

/// issue、revoke 必须按 subject 串行化；load 的续期只能更新现存记录，不能重建已撤销身份。
pub trait AuthStore: Send + Sync + 'static {
    fn health(&self) -> AuthFuture<'_, ()>;
    fn issue(
        &self,
        session: StoredAuthSession,
        policy: LoginPolicy,
        limit: usize,
        now: i64,
    ) -> AuthFuture<'_, ()>;
    /// 与 issue、revoke 同一串行化下，`current` 仍属于同一 subject 且有效时删除它并写入 `session`，返回 true；否则不写入并返回 false。
    fn replace<'a>(
        &'a self,
        current: &'a str,
        session: StoredAuthSession,
        now: i64,
    ) -> AuthFuture<'a, bool>;
    fn load<'a>(
        &'a self,
        id: &'a str,
        now: i64,
        touch: bool,
    ) -> AuthFuture<'a, Option<StoredAuthSession>>;
    fn list<'a>(&'a self, subject: &'a str, now: i64) -> AuthFuture<'a, Vec<StoredAuthSession>>;
    fn revoke<'a>(&'a self, subject: &'a str, scope: RevokeScope) -> AuthFuture<'a, u64>;
    fn prune(&self, now: i64, limit: usize) -> AuthFuture<'_, u64>;
}

fn replaced(policy: LoginPolicy, old: &StoredAuthSession, new: &StoredAuthSession) -> bool {
    old.principal.subject == new.principal.subject
        && match policy {
            LoginPolicy::Concurrent => false,
            LoginPolicy::ReplaceDevice => old.info.device == new.info.device,
            LoginPolicy::ReplaceAll => true,
        }
}
