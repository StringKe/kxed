use crate::{Cache, CacheError};
use kxed_core::crypto::VerifiedWebhook;
use std::future::Future;

impl Cache {
    /// 同一份投递只处理一次：第一次见到时运行 `handle` 并返回 `Ok(Some(..))`，按 [`VerifiedWebhook::replay_key`] 认出的重放返回 `Ok(None)`。
    /// `handle` 返回 `Err`、panic 或请求被取消时撤销去重键，对方原样重投会再处理；成功后键保留 `replay_window()`。
    /// 处理中到达的同一份投递按已处理返回；多进程要用 Redis 后端，主节点故障切换可能丢键，业务仍按事件 id 幂等。
    pub async fn once<S, T, E>(
        &self,
        hook: &VerifiedWebhook<S>,
        handle: impl Future<Output = Result<T, E>>,
    ) -> Result<Option<T>, E>
    where
        E: From<CacheError>,
    {
        let key = hook.replay_key();
        if !self
            .insert_if_absent(key, b"1".as_slice(), hook.replay_window())
            .await?
        {
            return Ok(None);
        }
        let mut claim = Claim {
            cache: self,
            key,
            settled: false,
        };
        match handle.await {
            Ok(value) => {
                claim.settled = true;
                Ok(Some(value))
            }
            Err(error) => {
                let undone = self.invalidate(key).await;
                claim.settled = true;
                if let Err(undo) = undone {
                    kept(key, &undo);
                }
                Err(error)
            }
        }
    }
}

/// `handle` panic 或 future 被丢弃时 `once` 走不到撤销那一步，由 drop 补上。
struct Claim<'a> {
    cache: &'a Cache,
    key: &'a str,
    settled: bool,
}

impl Drop for Claim<'_> {
    fn drop(&mut self) {
        if self.settled {
            return;
        }
        let (cache, key) = (self.cache.clone(), self.key.to_owned());
        match tokio::runtime::Handle::try_current() {
            Ok(runtime) => {
                runtime.spawn(async move {
                    if let Err(error) = cache.invalidate(key.as_str()).await {
                        kept(&key, &error);
                    }
                });
            }
            Err(_) => tracing::warn!(
                replay_key = self.key,
                "webhook replay key kept after unfinished processing: no tokio runtime to undo it; redeliveries count as replays until replay_window ends"
            ),
        }
    }
}

fn kept(key: &str, error: &CacheError) {
    tracing::warn!(
        replay_key = key,
        %error,
        "webhook replay key kept after failed processing; redeliveries count as replays until replay_window ends"
    );
}
