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
