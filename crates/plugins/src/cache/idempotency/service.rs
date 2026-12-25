use super::config::{IdempotencyConfig, MAX_CLIENT_KEY_BYTES};
use super::key::IdempotencyKey;
use super::outcome::{conflict_in_flight, record_outcome, resolve_existing, store_failure};
use super::store::{
    CompletedRecord, InFlightGuard, attach_operation_id_header, attach_replay_header,
    encode_in_flight, hash_custom_fingerprint, request_fingerprint, storage_key,
};
use crate::cache::Cache;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::response::{IntoResponse, Response};
use http_body_util::{BodyExt, Limited};
use kxed_core::{AppErr, IdempotencyKeyHeader, RequestContext};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use tower::{Layer, Service};

/// 声明式 HTTP 路由级幂等 Tower 层。
#[derive(Clone)]
pub struct IdempotencyLayer {
    cache: Cache,
    config: Arc<IdempotencyConfig>,
}

impl IdempotencyLayer {
    pub fn new(cache: Cache, config: IdempotencyConfig) -> Self {
        Self {
            cache,
            config: Arc::new(config),
        }
    }
}

impl<S> Layer<S> for IdempotencyLayer {
    type Service = IdempotencyService<S>;

    fn layer(&self, inner: S) -> Self::Service {
        IdempotencyService {
            inner,
            cache: self.cache.clone(),
            config: Arc::clone(&self.config),
        }
    }
}

/// 声明式 HTTP 路由级幂等 Tower 服务。
#[derive(Clone)]
pub struct IdempotencyService<S> {
    inner: S,
    cache: Cache,
    config: Arc<IdempotencyConfig>,
}

type ResponseFuture<E> = Pin<Box<dyn Future<Output = Result<Response, E>> + Send + 'static>>;

impl<S> Service<Request<Body>> for IdempotencyService<S>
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
        std::mem::swap(&mut self.inner, &mut inner);
        let cache = self.cache.clone();
        let config = Arc::clone(&self.config);
        Box::pin(async move { handle(inner, cache, config, request).await })
    }
}

struct PendingExecution {
    cache_key: String,
    marker: String,
    fingerprint: String,
    operation_id: String,
}

async fn handle<S>(
    mut inner: S,
    cache: Cache,
    config: Arc<IdempotencyConfig>,
    request: Request<Body>,
) -> Result<Response, S::Error>
where
    S: Service<Request<Body>, Response = Response>,
{
    if !config.applies_to(request.method()) {
        return inner.call(request).await;
    }
    let raw_key = match IdempotencyKeyHeader::client_key(request.headers()) {
        Ok(Some(key)) => {
            if key.len() > MAX_CLIENT_KEY_BYTES {
                return Ok(AppErr::bad_request("idempotency-key exceeds 256 bytes")
                    .with_code("task_invalid_idempotency_key")
                    .into_response());
            }
            key
        }
        Ok(None) if config.require_key => {
            return Ok(AppErr::bad_request("idempotency-key header is required")
                .with_code("cache_idempotency_key_required")
                .into_response());
        }
        Ok(None) => return inner.call(request).await,
        Err(err) => return Ok(err.into_response()),
    };
    let (parts, body) = request.into_parts();
    let scoped = match resolve_scoped_key(&config, &parts, &raw_key) {
        Ok(scoped) => scoped,
        Err(err) => return Ok(err.into_response()),
    };
    let cache_key = storage_key(&config.namespace, &scoped);
    let bytes = match Limited::new(body, config.max_request_bytes).collect().await {
        Ok(collected) => collected.to_bytes(),
        Err(_) => {
            return Ok(AppErr::new(
                StatusCode::PAYLOAD_TOO_LARGE,
                "request body too large for idempotency",
            )
            .with_code("cache_idempotency_body_too_large")
            .into_response());
        }
    };
    let req_with_bytes = Request::from_parts(parts, bytes);
    let fingerprint = compute_fingerprint(&config, &req_with_bytes);
    let (parts, bytes) = req_with_bytes.into_parts();
    let mut request = Request::from_parts(parts, Body::from(bytes));
    let operation_id = kxed_utils::id::next_id().to_string();
    let idempotency_key = IdempotencyKey::new(raw_key.clone(), scoped, operation_id.clone());
    request.extensions_mut().insert(idempotency_key);
    request
        .extensions_mut()
        .insert(kxed_core::OperationId::new(operation_id.clone()));
    let marker = encode_in_flight(&fingerprint, &operation_id);

    for attempt in 0..2 {
        match cache
            .insert_if_absent(
                cache_key.clone(),
                marker.as_bytes().to_vec(),
                config.in_flight_ttl,
            )
            .await
        {
            Ok(true) => {
                let pending = PendingExecution {
                    cache_key,
                    marker,
                    fingerprint,
                    operation_id,
                };
                return execute_and_commit(inner, cache, &config, pending, request).await;
            }
            Ok(false) => match cache.get(&cache_key).await {
                Ok(Some(raw)) => {
                    return Ok(resolve_existing(&config, &raw_key, &raw, &fingerprint));
                }
                Ok(None) if attempt == 0 => continue,
                Ok(None) => return Ok(conflict_in_flight(&config, &raw_key, None)),
                Err(err) => return store_failure(inner, &config, err, request).await,
            },
            Err(err) => return store_failure(inner, &config, err, request).await,
        }
    }
    Ok(conflict_in_flight(&config, &raw_key, None))
}

const MAX_CUSTOM_SCOPE_BYTES: usize = 512;

fn resolve_scoped_key(
    config: &IdempotencyConfig,
    parts: &axum::http::request::Parts,
    raw_key: &str,
) -> Result<String, AppErr> {
    if let Some(extractor) = &config.key_scope_extractor {
        if let Some(scope) = extractor(parts) {
            if scope.trim().is_empty()
                || scope.len() > MAX_CUSTOM_SCOPE_BYTES
                || scope.chars().any(char::is_control)
            {
                return Err(AppErr::bad_request(
                    "custom idempotency key scope must be 1..=512 non-control bytes",
                )
                .with_code("cache_invalid_idempotency_scope"));
            }
            return Ok(format!("custom:{}:{scope}:{raw_key}", scope.len()));
        }
    }
    IdempotencyKeyHeader::scope(parts.extensions.get::<RequestContext>(), raw_key)
        .map(|scoped| scoped.as_str().to_owned())
}

fn compute_fingerprint(config: &IdempotencyConfig, request: &Request<bytes::Bytes>) -> String {
    match &config.fingerprinter {
        Some(custom) => hash_custom_fingerprint(&custom(request)),
        None => {
            let path_and_query = request
                .uri()
                .path_and_query()
                .map_or("/", axum::http::uri::PathAndQuery::as_str);
            request_fingerprint(request.method(), path_and_query, request.body())
        }
    }
}

async fn execute_and_commit<S>(
    mut inner: S,
    cache: Cache,
    config: &IdempotencyConfig,
    pending: PendingExecution,
    request: Request<Body>,
) -> Result<Response, S::Error>
where
    S: Service<Request<Body>, Response = Response>,
{
    let mut guard = InFlightGuard::new(
        cache.clone(),
        pending.cache_key.clone(),
        pending.marker.clone(),
    );
    let response = inner.call(request).await?;
    let status = response.status();
    if status.is_server_error() && !config.cache_5xx {
        guard.release_now().await;
        record_outcome("bypass_5xx");
        return Ok(response);
    }
    let (parts, body) = response.into_parts();
    let Ok(collected) = Limited::new(body, config.max_response_bytes)
        .collect()
        .await
    else {
        guard.release_now().await;
        tracing::warn!(key = %pending.cache_key, "idempotency: response exceeds max_response_bytes; skipping cache");
        record_outcome("bypass_large");
        return Ok(AppErr::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "idempotent response exceeded buffer limit",
        )
        .with_code("cache_idempotency_response_too_large")
        .into_response());
    };
    let bytes = collected.to_bytes();
    let record = CompletedRecord::from_response(
        pending.fingerprint,
        pending.operation_id.clone(),
        &parts,
        bytes.clone(),
    );
    if let Some(encoded) = record.encode() {
        match cache
            .compare_and_swap(
                pending.cache_key.clone(),
                Some(pending.marker.as_bytes()),
                encoded,
                config.ttl,
            )
            .await
        {
            Ok(_) => guard.disarm(),
            Err(error) => {
                guard.disarm();
                tracing::warn!(key = %pending.cache_key, %error, "idempotency: failed to commit completed response");
            }
        }
    } else {
        guard.release_now().await;
    }
    record_outcome("executed");
    let mut rebuilt = Response::from_parts(parts, Body::from(bytes));
    attach_replay_header(&mut rebuilt, config.replay_header, false);
    attach_operation_id_header(&mut rebuilt, &pending.operation_id);
    Ok(rebuilt)
}
