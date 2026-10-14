use crate::{Cache, CacheError};
use kxed_core::crypto::VerifiedWebhook;
use std::future::Future;
use std::time::{Duration, UNIX_EPOCH};

/// 处理中标记的期限：进程在处理途中崩溃后，最长这么久内同一份投递按重放返回，之后重投再处理。
/// 它也是 `handle` 时长的上界，处理超过它时到达的重投会再处理一次，业务仍按事件 id 幂等。
pub const WEBHOOK_PROCESSING_TTL: Duration = Duration::from_secs(60);

const PROCESSING: &str = "processing:";
const PROCESSED: &[u8] = b"processed";

impl Cache {
    /// 同一份投递只处理一次：第一次见到时运行 `handle` 并返回 `Ok(Some(..))`，按 [`VerifiedWebhook::replay_key`] 认出的重放返回 `Ok(None)`。
    /// 处理前写 [`WEBHOOK_PROCESSING_TTL`] 的处理中标记，成功后改为保留 `replay_window()`；`handle` 返回 `Err`、panic 或请求被取消时撤销标记，
    /// 进程崩溃时标记过期后重投再处理。处理中到达的同一份投递按已处理返回；多进程要用 Redis 后端，主节点故障切换可能丢键，业务仍按事件 id 幂等。
    pub async fn once<S, T, E>(
        &self,
        hook: &VerifiedWebhook<S>,
        handle: impl Future<Output = Result<T, E>>,
    ) -> Result<Option<T>, E>
    where
        E: From<CacheError>,
    {
        let key = hook.replay_key();
        let Some(marker) = self.claim(key).await? else {
            return Ok(None);
        };
        let mut claim = Claim {
            cache: self,
            key,
            marker: Some(marker),
        };
        match handle.await {
            Ok(value) => {
                claim.marker = None;
                let kept = self
                    .insert_with_ttl(key, PROCESSED, hook.replay_window())
                    .await;
                if let Err(error) = kept {
                    tracing::warn!(
                        replay_key = key,
                        %error,
                        "webhook processed but its replay key was not extended; redeliveries are processed again once the processing marker expires"
                    );
                }
                Ok(Some(value))
            }
            Err(error) => {
                if let Some(marker) = claim.marker.take() {
                    release(self, key, &marker).await;
                }
                Err(error)
            }
        }
    }

    /// 键上是超过 [`WEBHOOK_PROCESSING_TTL`] 的处理中标记时按崩溃残留删掉再占一次；残留只在应用时钟前移（`TestClock`）时比后端期限先到。
    async fn claim(&self, key: &str) -> Result<Option<String>, CacheError> {
        for _ in 0..2 {
            let marker = format!("{PROCESSING}{}", now_millis());
            if self
                .insert_if_absent(key, marker.as_bytes(), WEBHOOK_PROCESSING_TTL)
                .await?
            {
                return Ok(Some(marker));
            }
            match self.get(key).await? {
                None => {}
                Some(value) if abandoned(&value) => self.invalidate(key).await?,
                Some(_) => return Ok(None),
            }
        }
        Ok(None)
    }
}

fn now_millis() -> u128 {
    kxed_core::clock::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis())
}

fn abandoned(value: &[u8]) -> bool {
    let started = std::str::from_utf8(value)
        .ok()
        .and_then(|text| text.strip_prefix(PROCESSING))
        .and_then(|millis| millis.parse::<u128>().ok());
    started.is_some_and(|started| {
        now_millis().saturating_sub(started) > WEBHOOK_PROCESSING_TTL.as_millis()
    })
}

/// 只撤销自己写的标记：处理超过 [`WEBHOOK_PROCESSING_TTL`] 后失败时，键可能已是后来者的标记或已处理记录。
async fn release(cache: &Cache, key: &str, marker: &str) {
    let undone = match cache.get(key).await {
        Ok(Some(value)) if &*value != marker.as_bytes() => Ok(()),
        Ok(_) => cache.invalidate(key).await,
        Err(error) => Err(error),
    };
    if let Err(error) = undone {
        tracing::warn!(
            replay_key = key,
            %error,
            "webhook processing marker kept after failed processing; redeliveries count as replays until WEBHOOK_PROCESSING_TTL ends"
        );
    }
}

/// `handle` panic 或 future 被丢弃时 `once` 走不到撤销那一步，由 drop 补上。
struct Claim<'a> {
    cache: &'a Cache,
    key: &'a str,
    marker: Option<String>,
}

impl Drop for Claim<'_> {
    fn drop(&mut self) {
        let Some(marker) = self.marker.take() else {
            return;
        };
        let (cache, key) = (self.cache.clone(), self.key.to_owned());
        match tokio::runtime::Handle::try_current() {
            Ok(runtime) => {
                runtime.spawn(async move { release(&cache, &key, &marker).await });
            }
            Err(_) => tracing::warn!(
                replay_key = self.key,
                "webhook processing marker kept after unfinished processing: no tokio runtime to undo it; redeliveries count as replays until WEBHOOK_PROCESSING_TTL ends"
            ),
        }
    }
}
