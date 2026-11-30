use crate::cache::http::config::ResponseCacheConfig;
use crate::cache::http::controller::ResponseCache;
use crate::cache::http::policy::{
    inspect_request, is_response_cacheable, CacheableRequest, RequestDecision,
};
use crate::cache::http::singleflight::{wait_for_leader, FlightGuard, FlightResult, FlightRole};
use crate::cache::http::store::{
    attach_status_header, declared_content_length, now_epoch_ms, CachedResponse,
};
use crate::cache::Cache;
use axum::body::{Body, HttpBody};
use axum::http::{Request, StatusCode};
use axum::response::Response;
use http_body_util::{BodyExt, Limited};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use tower::{Layer, Service};

#[derive(Clone, Copy)]
enum CacheOutcome {
    Hit,
    Miss,
    Bypass,
    Stale,
}

impl CacheOutcome {
    fn metric_label(self) -> &'static str {
        match self {
            Self::Hit => "hit",
            Self::Miss => "miss",
            Self::Bypass => "bypass",
            Self::Stale => "stale",
        }
    }

    fn header_label(self) -> &'static str {
        match self {
            Self::Hit => "HIT",
            Self::Miss => "MISS",
            Self::Bypass => "BYPASS",
            Self::Stale => "STALE",
        }
    }
}

fn record_outcome(outcome: CacheOutcome) {
    metrics::counter!("kxed_http_cache_requests_total", "outcome" => outcome.metric_label())
        .increment(1);
}

/// 匿名整页 HTTP 响应缓存 Tower 层。
#[derive(Clone)]
pub struct ResponseCacheLayer {
    inner: ResponseCache,
}

impl ResponseCacheLayer {
    pub fn new(cache: Cache, config: ResponseCacheConfig) -> Self {
        ResponseCache::new(cache, config).layer()
    }

    pub(crate) fn from_handle(inner: ResponseCache) -> Self {
        Self { inner }
    }

    /// 获取关联的控制句柄，用于按代或按标签主动失效缓存。
    pub fn handle(&self) -> ResponseCache {
        self.inner.clone()
    }
}

impl<S> Layer<S> for ResponseCacheLayer {
    type Service = ResponseCacheService<S>;

    fn layer(&self, inner: S) -> Self::Service {
        ResponseCacheService {
            inner,
            cache: self.inner.clone(),
        }
    }
}

/// 匿名整页 HTTP 响应缓存 Tower 服务。
#[derive(Clone)]
pub struct ResponseCacheService<S> {
    inner: S,
    cache: ResponseCache,
}

type ResponseFuture<E> = Pin<Box<dyn Future<Output = Result<Response, E>> + Send + 'static>>;

impl<S> Service<Request<Body>> for ResponseCacheService<S>
where
    S: Service<Request<Body>, Response = Response> + Clone + Send + 'static,
    S::Future: Send + 'static,
    S::Error: Send + 'static,
{
    type Response = Response;
    type Error = S::Error;
    type Future = ResponseFuture<S::Error>;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.inner.poll_ready(cx)
    }

    fn call(&mut self, request: Request<Body>) -> Self::Future {
        let mut inner = self.inner.clone();
        // 保留已就绪的服务实例，避免把未 poll_ready 的克隆交给下游调用。
        std::mem::swap(&mut self.inner, &mut inner);
        let cache = self.cache.clone();
        Box::pin(async move { handle_request(inner, cache, request).await })
    }
}

async fn handle_request<S>(
    inner: S,
    cache: ResponseCache,
    request: Request<Body>,
) -> Result<Response, S::Error>
where
    S: Service<Request<Body>, Response = Response>,
{
    let meta = match inspect_request(&request, &cache.config) {
        RequestDecision::Bypass => return bypass(inner, &cache, request).await,
        RequestDecision::Cacheable(meta) => meta,
    };
    let key = match cache.resolve_key(&meta).await {
        Ok(key) => key,
        Err(error) => {
            tracing::warn!(%error, "cache-http: generation lookup failed, bypassing cache");
            return bypass(inner, &cache, request).await;
        }
    };
    let mut stale_entry = None;
    if let Some(entry) = cache.fetch_cached(&key).await {
        if entry.is_fresh(now_epoch_ms()) {
            record_outcome(CacheOutcome::Hit);
            return Ok(entry.to_http_response(
                meta.is_head,
                &meta.if_none_match,
                cache.status_label(CacheOutcome::Hit.header_label()),
            ));
        }
        stale_entry = Some(entry);
    }
    // HEAD 未命中不回填正文缓存，避免空体污染 GET 缓存。
    if meta.is_head {
        return fetch_uncached(inner, &cache, request, &meta, stale_entry).await;
    }
    match cache.singleflight.acquire(&key) {
        FlightRole::Follower(inflight) => {
            if let Some(entry) = wait_for_leader(&inflight).await {
                record_outcome(CacheOutcome::Hit);
                return Ok(entry.to_http_response(
                    false,
                    &meta.if_none_match,
                    cache.status_label(CacheOutcome::Hit.header_label()),
                ));
            }
            fetch_uncached(inner, &cache, request, &meta, stale_entry).await
        }
        FlightRole::Leader(guard) => {
            fetch_as_leader(inner, &cache, request, &meta, key, stale_entry, guard).await
        }
    }
}

async fn bypass<S>(
    mut inner: S,
    cache: &ResponseCache,
    request: Request<Body>,
) -> Result<Response, S::Error>
where
    S: Service<Request<Body>, Response = Response>,
{
    let mut response = inner.call(request).await?;
    record_outcome(CacheOutcome::Bypass);
    attach_status_header(
        &mut response,
        cache.config.status_header,
        CacheOutcome::Bypass.header_label(),
    );
    Ok(response)
}

async fn fetch_as_leader<S>(
    mut inner: S,
    cache: &ResponseCache,
    request: Request<Body>,
    meta: &CacheableRequest,
    key: String,
    stale_entry: Option<Arc<CachedResponse>>,
    guard: FlightGuard,
) -> Result<Response, S::Error>
where
    S: Service<Request<Body>, Response = Response>,
{
    let response = inner.call(request).await?;
    if response.status().is_server_error() {
        if let Some(stale) = stale_entry {
            guard.finish(FlightResult::Failed);
            record_outcome(CacheOutcome::Stale);
            return Ok(stale.to_http_response(
                false,
                &meta.if_none_match,
                cache.status_label(CacheOutcome::Stale.header_label()),
            ));
        }
    }
    let (parts, body) = response.into_parts();
    let too_large = declared_content_length(&parts.headers)
        .is_some_and(|len| len > cache.config.max_body_bytes)
        || body.size_hint().lower() > cache.config.max_body_bytes as u64;
    if !is_response_cacheable(&parts, &cache.config) || too_large {
        guard.finish(FlightResult::Failed);
        record_outcome(CacheOutcome::Bypass);
        let mut response = Response::from_parts(parts, body);
        attach_status_header(
            &mut response,
            cache.config.status_header,
            CacheOutcome::Bypass.header_label(),
        );
        return Ok(response);
    }
    let bytes = match Limited::new(body, cache.config.max_body_bytes)
        .collect()
        .await
    {
        Ok(collected) => collected.to_bytes(),
        Err(error) => {
            guard.finish(FlightResult::Failed);
            tracing::warn!(%error, "cache-http: response body exceeded max_body_bytes or failed to stream");
            record_outcome(CacheOutcome::Bypass);
            let mut response = Response::builder()
                .status(StatusCode::BAD_GATEWAY)
                .body(Body::empty())
                .expect("502 response is valid");
            attach_status_header(
                &mut response,
                cache.config.status_header,
                CacheOutcome::Bypass.header_label(),
            );
            return Ok(response);
        }
    };
    let entry = Arc::new(CachedResponse::from_upstream(
        &parts,
        bytes,
        cache.config.ttl,
        cache.config.stale_if_error,
    ));
    cache.store_cached(key, &entry).await;
    guard.finish(FlightResult::Cached(Arc::clone(&entry)));
    record_outcome(CacheOutcome::Miss);
    Ok(entry.to_http_response(
        false,
        &meta.if_none_match,
        cache.status_label(CacheOutcome::Miss.header_label()),
    ))
}

async fn fetch_uncached<S>(
    mut inner: S,
    cache: &ResponseCache,
    request: Request<Body>,
    meta: &CacheableRequest,
    stale_entry: Option<Arc<CachedResponse>>,
) -> Result<Response, S::Error>
where
    S: Service<Request<Body>, Response = Response>,
{
    let mut response = inner.call(request).await?;
    if response.status().is_server_error() {
        if let Some(stale) = stale_entry {
            record_outcome(CacheOutcome::Stale);
            return Ok(stale.to_http_response(
                meta.is_head,
                &meta.if_none_match,
                cache.status_label(CacheOutcome::Stale.header_label()),
            ));
        }
    }
    record_outcome(CacheOutcome::Miss);
    attach_status_header(
        &mut response,
        cache.config.status_header,
        CacheOutcome::Miss.header_label(),
    );
    Ok(response)
}
