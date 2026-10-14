use crate::{Cache, CacheError};
use kxed_core::crypto::VerifiedWebhook;

impl Cache {
    /// 按 [`VerifiedWebhook::replay_key`] 记下这份投递，保留 `replay_window()`；第一次见到返回 `true`，重放返回 `false`。
    /// 处理失败时 `invalidate(hook.replay_key())`，对方原样重投才会再处理；多进程要用 Redis 后端才是全集群去重。
    pub async fn first_delivery<S>(&self, hook: &VerifiedWebhook<S>) -> Result<bool, CacheError> {
        self.insert_if_absent(hook.replay_key(), b"1".as_slice(), hook.replay_window())
            .await
    }
}
