use crate::cache::http::config::ResponseCacheConfig;
use crate::cache::http::policy::{CacheableRequest, build_cache_key};
use crate::cache::http::service::ResponseCacheLayer;
use crate::cache::http::singleflight::Singleflight;
use crate::cache::http::store::CachedResponse;
use crate::cache::lock::owner_token;
use crate::cache::{Cache, CacheError, TAG_GENERATION_TTL};
use std::sync::Arc;
use std::time::Duration;

/// 匿名整页 HTTP 响应缓存控制句柄，用于构建中间件层及按代/按标签批量失效。
#[derive(Clone)]
pub struct ResponseCache {
    pub(crate) cache: Cache,
    pub(crate) config: Arc<ResponseCacheConfig>,
    pub(crate) singleflight: Arc<Singleflight>,
}

impl ResponseCache {
    pub fn new(cache: Cache, config: ResponseCacheConfig) -> Self {
        Self {
            cache,
            config: Arc::new(config),
            singleflight: Arc::new(Singleflight::default()),
        }
    }

    /// 返回可挂入 `Router::layer` 或 `RouteGroup::layer` 的 Tower 中间件层。
    pub fn layer(&self) -> ResponseCacheLayer {
        ResponseCacheLayer::from_handle(self.clone())
    }

    /// 递增当前命名空间的总代次，使既有缓存条目立即不可见，无需扫描 Redis `KEYS`。
    pub async fn invalidate_all(&self) -> Result<(), CacheError> {
        self.cache
            .insert_with_ttl(
                global_generation_key(&self.config.namespace),
                owner_token().into_bytes(),
                TAG_GENERATION_TTL,
            )
            .await
    }

    /// 递增指定标签的代次，使关联该标签的缓存条目立即不可见。
    pub async fn invalidate_tag(&self, tag: &str) -> Result<(), CacheError> {
        self.cache
            .insert_with_ttl(
                tag_generation_key(&self.config.namespace, tag),
                owner_token().into_bytes(),
                TAG_GENERATION_TTL,
            )
            .await
    }

    pub(crate) async fn resolve_key(
        &self,
        request: &CacheableRequest,
    ) -> Result<String, CacheError> {
        let global_gen = self
            .load_generation(&global_generation_key(&self.config.namespace))
            .await?;
        let mut tag_gens = Vec::with_capacity(self.config.tags.len());
        for tag in &self.config.tags {
            let tag_gen = self
                .load_generation(&tag_generation_key(&self.config.namespace, tag))
                .await?;
            tag_gens.push((tag.clone(), tag_gen));
        }
        Ok(build_cache_key(
            &self.config,
            &global_gen,
            &tag_gens,
            request,
        ))
    }

    async fn load_generation(&self, key: &str) -> Result<String, CacheError> {
        if let Some(stored) = self.cache.get(key).await? {
            return Ok(String::from_utf8_lossy(&stored).into_owned());
        }
        let fresh = owner_token();
        if self
            .cache
            .insert_if_absent(key, fresh.as_bytes(), TAG_GENERATION_TTL)
            .await?
        {
            return Ok(fresh);
        }
        Ok(match self.cache.get(key).await? {
            Some(stored) => String::from_utf8_lossy(&stored).into_owned(),
            None => fresh,
        })
    }

    pub(crate) async fn fetch_cached(&self, key: &str) -> Option<Arc<CachedResponse>> {
        match self.cache.get(key).await {
            Ok(Some(bytes)) => serde_json::from_slice::<CachedResponse>(&bytes)
                .ok()
                .map(Arc::new),
            Ok(None) => None,
            Err(error) => {
                tracing::warn!(%error, "cache-http: cache read failed, falling back to origin");
                None
            }
        }
    }

    pub(crate) async fn store_cached(&self, key: String, entry: &CachedResponse) {
        let Ok(payload) = serde_json::to_vec(entry) else {
            return;
        };
        let storage_ttl = self
            .config
            .ttl
            .saturating_add(self.config.stale_if_error.unwrap_or(Duration::ZERO));
        if let Err(error) = self.cache.insert_with_ttl(key, payload, storage_ttl).await {
            tracing::warn!(%error, "cache-http: cache write skipped");
        }
    }

    pub(crate) fn status_label(&self, label: &'static str) -> Option<&'static str> {
        self.config.status_header.then_some(label)
    }
}

fn global_generation_key(namespace: &str) -> String {
    format!("kxed:http_cache:gen:{namespace}")
}

fn tag_generation_key(namespace: &str, tag: &str) -> String {
    format!("kxed:http_cache:tag:{namespace}:{tag}")
}
