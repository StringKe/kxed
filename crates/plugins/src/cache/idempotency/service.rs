use super::config::{IdempotencyConfig, MAX_CLIENT_KEY_BYTES};
use super::key::IdempotencyKey;
use super::outcome::{conflict_in_flight, record_outcome, resolve_existing, store_failure};
use super::store::{
    CompletedRecord, InFlightGuard, attach_operation_id_header, attach_replay_header,
    encode_in_flight, hash_custom_fingerprint, request_fingerprint, storage_key,
};
use crate::cache::Cache;
use kxed_core::http::middleware::{BoxHttpService, HttpService, Middleware};
use kxed_core::http::request::Parts;
use kxed_core::http::response::IntoResponse;
use kxed_core::http::uri::PathAndQuery;
use kxed_core::http::{Body, Request, Response, StatusCode, to_bytes};
use kxed_core::{AppErr, IdempotencyKeyHeader, RequestContext};
use std::future::Future;
use std::sync::Arc;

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

impl Middleware for IdempotencyLayer {
    fn wrap(&self, next: BoxHttpService) -> BoxHttpService {
        BoxHttpService::new(IdempotencyService {
            inner: next,
            cache: self.cache.clone(),
            config: Arc::clone(&self.config),
        })
    }
}

/// 声明式 HTTP 路由级幂等服务。
#[derive(Clone)]
pub struct IdempotencyService {
    inner: BoxHttpService,
    cache: Cache,
    config: Arc<IdempotencyConfig>,
}

impl HttpService for IdempotencyService {
    fn call(&self, request: Request) -> impl Future<Output = Response> + Send {
        let inner = self.inner.clone();
        let cache = self.cache.clone();
        let config = Arc::clone(&self.config);
        async move { Box::pin(handle(inner, cache, config, request)).await }
    }
}

struct PendingExecution {
    cache_key: String,
    marker: String,
    fingerprint: String,
    operation_id: String,
}

async fn handle(
    inner: BoxHttpService,
    cache: Cache,
    config: Arc<IdempotencyConfig>,
    request: Request<Body>,
) -> Response {
    if !config.applies_to(request.method()) {
        return inner.call(request).await;
    }
    let raw_key = match IdempotencyKeyHeader::client_key(request.headers()) {
        Ok(Some(key)) => {
            if key.len() > MAX_CLIENT_KEY_BYTES {
                return AppErr::bad_request("idempotency-key exceeds 256 bytes")
                    .with_code("task_invalid_idempotency_key")
                    .into_response();
            }
            key
        }
        Ok(None) if config.require_key => {
            return AppErr::bad_request("idempotency-key header is required")
                .with_code("cache_idempotency_key_required")
                .into_response();
        }
        Ok(None) => return inner.call(request).await,
        Err(err) => return err.into_response(),
    };
    let (parts, body) = request.into_parts();
    let scoped = match resolve_scoped_key(&config, &parts, &raw_key) {
        Ok(scoped) => scoped,
        Err(err) => return err.into_response(),
    };
    let cache_key = storage_key(&config.namespace, &scoped);
    let Ok(bytes) = to_bytes(body, config.max_request_bytes).await else {
        return AppErr::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            "request body too large for idempotency",
        )
        .with_code("cache_idempotency_body_too_large")
        .into_response();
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
                return Box::pin(execute_and_commit(inner, cache, &config, pending, request)).await;
            }
            Ok(false) => match cache.get(&cache_key).await {
                Ok(Some(raw)) => {
                    return resolve_existing(&config, &raw_key, &raw, &fingerprint);
                }
                Ok(None) if attempt == 0 => continue,
                Ok(None) => return conflict_in_flight(&config, &raw_key, None),
                Err(err) => return store_failure(inner, &config, err, request).await,
            },
            Err(err) => return store_failure(inner, &config, err, request).await,
        }
    }
    conflict_in_flight(&config, &raw_key, None)
}

const MAX_CUSTOM_SCOPE_BYTES: usize = 512;

fn resolve_scoped_key(
    config: &IdempotencyConfig,
    parts: &Parts,
    raw_key: &str,
) -> Result<String, AppErr> {
    if let Some(extractor) = &config.key_scope_extractor
        && let Some(scope) = extractor(parts)
    {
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
                .map_or("/", PathAndQuery::as_str);
            request_fingerprint(request.method(), path_and_query, request.body())
        }
    }
}

async fn execute_and_commit(
    inner: BoxHttpService,
    cache: Cache,
    config: &IdempotencyConfig,
    pending: PendingExecution,
    request: Request<Body>,
) -> Response {
    let mut guard = InFlightGuard::new(
        cache.clone(),
        pending.cache_key.clone(),
        pending.marker.clone(),
    );
    let response = inner.call(request).await;
    let status = response.status();
    if status.is_server_error() && !config.cache_5xx {
        guard.release_now().await;
        record_outcome("bypass_5xx");
        return response;
    }
    let (parts, body) = response.into_parts();
    let Ok(bytes) = to_bytes(body, config.max_response_bytes).await else {
        guard.release_now().await;
        tracing::warn!(key = %pending.cache_key, "idempotency: response exceeds max_response_bytes; skipping cache");
        record_outcome("bypass_large");
        return AppErr::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "idempotent response exceeded buffer limit",
        )
        .with_code("cache_idempotency_response_too_large")
        .into_response();
    };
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
    rebuilt
}
