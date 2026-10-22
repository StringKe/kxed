//! 按标签批量失效：每个标签在 cache 里存一份随机代次，值 key 内嵌所属标签的当前代次，失效就是换一份新代次。
//! 代次丢失（容量淘汰、`time_to_idle`、`invalidate_all`）时重新生成，旧 key 随之不可见，只损失命中率。

use crate::compute::tolerate;
use crate::lock::owner_token;
use crate::{Cache, CacheError, CacheValue};
use serde::de::DeserializeOwned;
use serde::Serialize;
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

/// 共享 Redis 在 `noeviction` 下不能留下永不过期的 key；代次过期只损失命中率，已失效的值不会重新可见。
pub const TAG_GENERATION_TTL: Duration = Duration::from_secs(7 * 24 * 3_600);

impl Cache {
    /// 返回绑定这组标签的句柄；标签的顺序与重复不影响结果。
    ///
    /// ```
    /// use kxed_plugin_cache::{Cache, CacheError};
    ///
    /// async fn drop_user_caches(cache: &Cache) -> Result<(), CacheError> {
    ///     cache.tags(&["user:7"]).invalidate().await
    /// }
    /// ```
    pub fn tags<S: AsRef<str>>(&self, tags: &[S]) -> TaggedCache {
        let mut tags: Vec<String> = tags.iter().map(|tag| tag.as_ref().to_owned()).collect();
        tags.sort_unstable();
        tags.dedup();
        TaggedCache {
            cache: self.clone(),
            tags: tags.into(),
        }
    }
}

/// [`Cache::tags`] 返回的句柄：读写的 key 内嵌每个标签的当前代次，任一标签 `invalidate` 后，带这个标签写入的值全部不可见，
/// 旧 key 按各自的期限过期。两种后端结论一致，Redis 后端对所有进程立即生效。
#[derive(Clone)]
pub struct TaggedCache {
    cache: Cache,
    tags: Arc<[String]>,
}

impl TaggedCache {
    pub async fn get(&self, key: &str) -> Result<Option<CacheValue>, CacheError> {
        self.cache.get(&self.scoped(key).await?).await
    }

    pub async fn insert(&self, key: &str, value: impl Into<CacheValue>) -> Result<(), CacheError> {
        self.cache.insert(self.scoped(key).await?, value).await
    }

    pub async fn insert_with_ttl(
        &self,
        key: &str,
        value: impl Into<CacheValue>,
        ttl: Duration,
    ) -> Result<(), CacheError> {
        self.cache
            .insert_with_ttl(self.scoped(key).await?, value, ttl)
            .await
    }

    /// 语义同 [`Cache::get_or_compute_json`]；标签代次读不到时照常计算并返回，不让缓存故障变成读路径故障。
    pub async fn get_or_compute_json<V, E, F, Fut>(
        &self,
        key: &str,
        ttl: Duration,
        compute: F,
    ) -> Result<V, E>
    where
        V: Serialize + DeserializeOwned,
        E: From<CacheError>,
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<V, E>>,
    {
        match self.scoped(key).await {
            Ok(scoped) => self.cache.get_or_compute_json(scoped, ttl, compute).await,
            Err(error) => {
                tolerate::<E>(error)?;
                compute().await
            }
        }
    }

    /// 每个标签换一份新代次，带这些标签写入的值立即不可见。部分标签失败时返回错误，重试是幂等的。
    pub async fn invalidate(&self) -> Result<(), CacheError> {
        for tag in self.tags.iter() {
            self.cache
                .insert_with_ttl(
                    generation_key(tag),
                    owner_token().into_bytes(),
                    TAG_GENERATION_TTL,
                )
                .await?;
        }
        Ok(())
    }

    async fn scoped(&self, key: &str) -> Result<String, CacheError> {
        let mut scoped = String::from("tagged");
        for tag in self.tags.iter() {
            scoped.push(':');
            scoped.push_str(&self.generation(tag).await?);
        }
        scoped.push('#');
        scoped.push_str(key);
        Ok(scoped)
    }

    async fn generation(&self, tag: &str) -> Result<String, CacheError> {
        let key = generation_key(tag);
        if let Some(stored) = self.cache.get(&key).await? {
            return Ok(String::from_utf8_lossy(&stored).into_owned());
        }
        let fresh = owner_token();
        if self
            .cache
            .insert_if_absent(key.as_str(), fresh.as_bytes(), TAG_GENERATION_TTL)
            .await?
        {
            return Ok(fresh);
        }
        Ok(match self.cache.get(&key).await? {
            Some(stored) => String::from_utf8_lossy(&stored).into_owned(),
            None => fresh,
        })
    }
}

fn generation_key(tag: &str) -> String {
    format!("kxed:tag:{tag}")
}
