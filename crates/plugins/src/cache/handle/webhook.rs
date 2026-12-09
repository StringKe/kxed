use crate::cache::claim::{now_ms, InFlightGuard};
use crate::cache::{Cache, CacheError};
use kxed_core::crypto::VerifiedWebhook;
use std::future::Future;
use std::time::Duration;

/// Webhook 处理中占坑标记的保护期，崩溃未完成时在此期限后允许重投再次处理。
pub const WEBHOOK_PROCESSING_TTL: Duration = Duration::from_secs(60);

const PROCESSING: &str = "processing:";
const PROCESSED: &[u8] = b"processed";

impl Cache {
    /// 按 [`VerifiedWebhook::replay_key`] 保证单次投递幂等：首次执行 `handle` 并写入 `replay_window()` 完成标记，重放返回 `Ok(None)`，失败或取消时自动撤回处理中标记。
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
        let mut guard = InFlightGuard::new(self.clone(), key.to_owned(), marker);
        match handle.await {
            Ok(value) => {
                guard.disarm();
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
                guard.release_now().await;
                Err(error)
            }
        }
    }

    /// 键上是超过 [`WEBHOOK_PROCESSING_TTL`] 的处理中标记时按崩溃残留比较后删除再占一次；残留只在应用时钟前移（`TestClock`）时比后端期限先到。
    async fn claim(&self, key: &str) -> Result<Option<String>, CacheError> {
        for _ in 0..2 {
            let marker = format!("{PROCESSING}{}", now_ms());
            if self
                .insert_if_absent(key, marker.as_bytes(), WEBHOOK_PROCESSING_TTL)
                .await?
            {
                return Ok(Some(marker));
            }
            let Some(value) = self.get(key).await? else {
                continue;
            };
            match abandoned(&value) {
                Some(stale) => {
                    self.remove_if_equal(key, stale).await?;
                }
                None => return Ok(None),
            }
        }
        Ok(None)
    }
}

/// 超过 [`WEBHOOK_PROCESSING_TTL`] 的处理中标记原样返回，供比较后删除。
fn abandoned(value: &[u8]) -> Option<&str> {
    let text = std::str::from_utf8(value).ok()?;
    let started = text.strip_prefix(PROCESSING)?.parse::<u128>().ok()?;
    (now_ms().saturating_sub(started) > WEBHOOK_PROCESSING_TTL.as_millis()).then_some(text)
}
