use super::config::{IdempotencyConfig, MAX_CLIENT_KEY_BYTES};
use super::key::IdempotencyKey;
use super::store::{
    attach_operation_id_header, attach_replay_header, decode_entry, encode_in_flight,
    hash_custom_fingerprint, request_fingerprint, storage_key, CompletedRecord, InFlightGuard,
    StoredEntry,
};
use crate::cache::Cache;
use axum::body::Body;
use axum::http::header::{HeaderValue, RETRY_AFTER};
use axum::http::{Request, StatusCode};
use axum::response::{IntoResponse, Response};
use http_body_util::{BodyExt, Limited};
use kxed_core::{AppErr, IdempotencyKeyHeader, RequestContext};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use tower::{Layer, Service};

fn record_outcome(outcome: &'static str) {
    metrics::counter!("kxed_http_idempotency_requests_total", "outcome" => outcome).increment(1);
}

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
    let scoped =
        match IdempotencyKeyHeader::scope(request.extensions().get::<RequestContext>(), &raw_key) {
            Ok(scoped) => scoped,
            Err(err) => return Ok(err.into_response()),
        };
    let cache_key = storage_key(&config.namespace, scoped.as_str());
    let (parts, body) = request.into_parts();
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
    let idempotency_key =
        IdempotencyKey::new(raw_key, scoped.as_str().to_owned(), operation_id.clone());
    request.extensions_mut().insert(idempotency_key);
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
                    return Ok(resolve_existing(&raw, &fingerprint, config.replay_header));
                }
                Ok(None) if attempt == 0 => continue,
                Ok(None) => return Ok(conflict_in_flight(None)),
                Err(err) => return store_failure(inner, &config, err, request).await,
            },
            Err(err) => return store_failure(inner, &config, err, request).await,
        }
    }
    Ok(conflict_in_flight(None))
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

fn resolve_existing(raw: &[u8], fingerprint: &str, replay_header: bool) -> Response {
    match decode_entry(raw) {
        StoredEntry::InFlight {
            fingerprint: stored,
            operation_id,
        } => {
            if stored == fingerprint {
                record_outcome("conflict_in_flight");
                conflict_in_flight(Some(&operation_id))
            } else {
                record_outcome("conflict_mismatch");
                conflict_mismatch()
            }
        }
        StoredEntry::Completed(record) => {
            if record.fingerprint == fingerprint {
                record_outcome("replayed");
                record.to_http_response(replay_header)
            } else {
                record_outcome("conflict_mismatch");
                conflict_mismatch()
            }
        }
        StoredEntry::Corrupt => {
            record_outcome("store_error");
            AppErr::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "idempotency record is corrupt",
            )
            .with_code("cache_idempotency_store_unavailable")
            .into_response()
        }
    }
}

fn conflict_in_flight(operation_id: Option<&str>) -> Response {
    let mut conflict = AppErr::new(
        StatusCode::CONFLICT,
        "a request with this idempotency-key is currently in progress",
    )
    .with_code("cache_idempotency_in_flight_conflict");
    if let Some(op_id) = operation_id {
        conflict = conflict.with_detail("operation_id", op_id);
    }
    let mut response = conflict.into_response();
    response
        .headers_mut()
        .insert(RETRY_AFTER, HeaderValue::from_static("1"));
    if let Some(op_id) = operation_id {
        attach_operation_id_header(&mut response, op_id);
    }
    response
}

fn conflict_mismatch() -> Response {
    AppErr::new(
        StatusCode::CONFLICT,
        "idempotency-key was already used with a different request fingerprint",
    )
    .with_code("idempotency_conflict")
    .into_response()
}

async fn store_failure<S>(
    mut inner: S,
    config: &IdempotencyConfig,
    error: crate::cache::CacheError,
    request: Request<Body>,
) -> Result<Response, S::Error>
where
    S: Service<Request<Body>, Response = Response>,
{
    record_outcome("store_error");
    if config.fail_open {
        tracing::warn!(%error, "idempotency: store unavailable, failing open");
        return inner.call(request).await;
    }
    tracing::warn!(%error, "idempotency: store unavailable, failing closed with 503");
    Ok(AppErr::new(
        StatusCode::SERVICE_UNAVAILABLE,
        "idempotency store is unavailable",
    )
    .with_code("cache_idempotency_store_unavailable")
    .into_response())
}
