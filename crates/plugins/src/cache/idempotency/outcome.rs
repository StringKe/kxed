use super::config::{IdempotencyConfig, IdempotencyConflict};
use super::store::{attach_operation_id_header, decode_entry, StoredEntry};
use axum::body::Body;
use axum::http::header::{HeaderValue, RETRY_AFTER};
use axum::http::{Request, StatusCode};
use axum::response::{IntoResponse, Response};
use kxed_core::AppErr;
use tower::Service;

pub(crate) fn record_outcome(outcome: &'static str) {
    metrics::counter!("kxed_http_idempotency_requests_total", "outcome" => outcome).increment(1);
}

pub(crate) fn resolve_existing(
    config: &IdempotencyConfig,
    raw_key: &str,
    raw: &[u8],
    fingerprint: &str,
) -> Response {
    match decode_entry(raw) {
        StoredEntry::InFlight {
            fingerprint: stored,
            operation_id,
        } => {
            if stored == fingerprint {
                record_outcome("conflict_in_flight");
                conflict_in_flight(config, raw_key, operation_id.as_deref())
            } else {
                record_outcome("conflict_mismatch");
                conflict_mismatch(config, raw_key)
            }
        }
        StoredEntry::Completed(record) => {
            if record.fingerprint == fingerprint {
                record_outcome("replayed");
                record.to_http_response(config.replay_header)
            } else {
                record_outcome("conflict_mismatch");
                conflict_mismatch(config, raw_key)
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

pub(crate) fn conflict_in_flight(
    config: &IdempotencyConfig,
    raw_key: &str,
    operation_id: Option<&str>,
) -> Response {
    let conflict = IdempotencyConflict::InFlight {
        raw_key: raw_key.to_owned(),
        operation_id: operation_id.map(str::to_owned),
    };
    render_conflict(config, &conflict)
}

fn conflict_mismatch(config: &IdempotencyConfig, raw_key: &str) -> Response {
    let conflict = IdempotencyConflict::PayloadMismatch {
        raw_key: raw_key.to_owned(),
    };
    render_conflict(config, &conflict)
}

fn render_conflict(config: &IdempotencyConfig, conflict: &IdempotencyConflict) -> Response {
    if let Some(formatter) = &config.conflict_formatter {
        return formatter(conflict);
    }
    conflict.default_response()
}

pub(crate) fn default_conflict_in_flight(operation_id: Option<&str>) -> Response {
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

pub(crate) fn default_conflict_mismatch() -> Response {
    AppErr::new(
        StatusCode::CONFLICT,
        "idempotency-key was already used with a different request fingerprint",
    )
    .with_code("idempotency_conflict")
    .into_response()
}

pub(crate) async fn store_failure<S>(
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
