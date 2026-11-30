use super::protocol::{
    build_location, check_patch_content_type, check_tus_resumable, format_http_date,
    parse_upload_checksum, parse_upload_length, parse_upload_metadata, parse_upload_offset,
    verify_sha256_checksum, HEADER_TUS_CHECKSUM_ALGORITHM, HEADER_TUS_EXTENSION,
    HEADER_TUS_MAX_SIZE, HEADER_TUS_RESUMABLE, HEADER_TUS_VERSION, HEADER_UPLOAD_EXPIRES,
    HEADER_UPLOAD_LENGTH, HEADER_UPLOAD_OFFSET, TUS_CHECKSUM_ALGORITHM, TUS_EXTENSIONS,
    TUS_VERSION,
};
use super::{TusError, TusService};
use axum::body::Body;
use axum::extract::{OriginalUri, Path, State};
use axum::http::header::{CACHE_CONTROL, CONTENT_LENGTH, LOCATION};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::Response;
use axum::routing::{head, options};
use axum::Router;
use bytes::Bytes;
use http_body_util::{BodyExt, Limited};

pub(crate) fn build(service: TusService) -> Router {
    Router::new()
        .route("/", options(handle_options).post(handle_create))
        .route(
            "/{id}",
            head(handle_head)
                .patch(handle_patch)
                .delete(handle_delete)
                .options(handle_options),
        )
        .with_state(service)
}

async fn handle_options(State(service): State<TusService>) -> Response {
    let mut response = Response::new(Body::empty());
    *response.status_mut() = StatusCode::NO_CONTENT;
    let headers = response.headers_mut();
    headers.insert(HEADER_TUS_RESUMABLE, HeaderValue::from_static(TUS_VERSION));
    headers.insert(HEADER_TUS_VERSION, HeaderValue::from_static(TUS_VERSION));
    headers.insert(
        HEADER_TUS_MAX_SIZE,
        HeaderValue::from(service.config().max_size),
    );
    headers.insert(
        HEADER_TUS_EXTENSION,
        HeaderValue::from_static(TUS_EXTENSIONS),
    );
    headers.insert(
        HEADER_TUS_CHECKSUM_ALGORITHM,
        HeaderValue::from_static(TUS_CHECKSUM_ALGORITHM),
    );
    response
}

async fn handle_create(
    State(service): State<TusService>,
    original_uri: OriginalUri,
    headers: HeaderMap,
) -> Result<Response, TusError> {
    check_tus_resumable(&headers)?;
    let upload_length = parse_upload_length(&headers)?;
    let metadata = parse_upload_metadata(&headers)?;
    let created = service
        .create_upload(upload_length, metadata, headers)
        .await?;
    let location = build_location(
        &service.config().mount_path,
        original_uri.0.path(),
        &created.upload_id,
    );
    let location_value = HeaderValue::from_str(&location).map_err(|_| {
        TusError::InvalidConfig("mount_path produces invalid Location header".to_owned())
    })?;
    let mut response = Response::new(Body::empty());
    *response.status_mut() = StatusCode::CREATED;
    let resp_headers = response.headers_mut();
    resp_headers.insert(HEADER_TUS_RESUMABLE, HeaderValue::from_static(TUS_VERSION));
    resp_headers.insert(LOCATION, location_value);
    resp_headers.insert(HEADER_UPLOAD_OFFSET, HeaderValue::from(created.offset));
    if let Some(expires_at) = created.expires_at_secs {
        insert_expires(resp_headers, expires_at);
    }
    Ok(response)
}

async fn handle_head(
    State(service): State<TusService>,
    Path(upload_id): Path<String>,
    headers: HeaderMap,
) -> Result<Response, TusError> {
    check_tus_resumable(&headers)?;
    let status = service.head_upload(&upload_id).await?;
    let mut response = Response::new(Body::empty());
    *response.status_mut() = StatusCode::OK;
    let resp_headers = response.headers_mut();
    resp_headers.insert(HEADER_TUS_RESUMABLE, HeaderValue::from_static(TUS_VERSION));
    resp_headers.insert(HEADER_UPLOAD_OFFSET, HeaderValue::from(status.offset));
    resp_headers.insert(
        HEADER_UPLOAD_LENGTH,
        HeaderValue::from(status.upload_length),
    );
    resp_headers.insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    insert_expires(resp_headers, status.expires_at_secs);
    Ok(response)
}

async fn handle_patch(
    State(service): State<TusService>,
    Path(upload_id): Path<String>,
    headers: HeaderMap,
    body: Body,
) -> Result<Response, TusError> {
    check_tus_resumable(&headers)?;
    check_patch_content_type(&headers)?;
    let offset = parse_upload_offset(&headers)?;
    let checksum = parse_upload_checksum(&headers)?;
    let max_patch = service.config().max_patch_bytes;
    if let Some(declared) = headers
        .get(CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|raw| raw.trim().parse::<u64>().ok())
    {
        if declared > max_patch {
            return Err(TusError::TooLarge {
                max_bytes: max_patch,
            });
        }
    }
    let chunk = read_bounded_body(body, max_patch).await?;
    if let Some(expected) = checksum {
        verify_sha256_checksum(&chunk, &expected)?;
    }
    let outcome = service.patch_upload(&upload_id, offset, chunk).await?;
    let mut response = Response::new(Body::empty());
    *response.status_mut() = StatusCode::NO_CONTENT;
    let resp_headers = response.headers_mut();
    resp_headers.insert(HEADER_TUS_RESUMABLE, HeaderValue::from_static(TUS_VERSION));
    resp_headers.insert(HEADER_UPLOAD_OFFSET, HeaderValue::from(outcome.offset));
    if let Some(expires_at) = outcome.expires_at_secs {
        insert_expires(resp_headers, expires_at);
    }
    Ok(response)
}

async fn handle_delete(
    State(service): State<TusService>,
    Path(upload_id): Path<String>,
    headers: HeaderMap,
) -> Result<Response, TusError> {
    check_tus_resumable(&headers)?;
    service.delete_upload(&upload_id).await?;
    let mut response = Response::new(Body::empty());
    *response.status_mut() = StatusCode::NO_CONTENT;
    response
        .headers_mut()
        .insert(HEADER_TUS_RESUMABLE, HeaderValue::from_static(TUS_VERSION));
    Ok(response)
}

async fn read_bounded_body(body: Body, max_bytes: u64) -> Result<Bytes, TusError> {
    let limit = usize::try_from(max_bytes).unwrap_or(usize::MAX);
    let collected = Limited::new(body, limit).collect().await.map_err(|error| {
        if error.is::<http_body_util::LengthLimitError>() {
            TusError::TooLarge { max_bytes }
        } else {
            TusError::Rejected(format!("failed to read PATCH request body: {error}"))
        }
    })?;
    Ok(collected.to_bytes())
}

fn insert_expires(headers: &mut HeaderMap, unix_secs: u64) {
    let formatted = format_http_date(unix_secs);
    if let Ok(value) = HeaderValue::from_str(&formatted) {
        headers.insert(HEADER_UPLOAD_EXPIRES, value);
    }
}
