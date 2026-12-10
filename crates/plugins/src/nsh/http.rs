use crate::nsh::crypto::sha256_hex;
use crate::nsh::NshHandle;
use axum::extract::{Path, State};
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE};
use axum::http::{HeaderName, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use kxed_core::AppErr;
use std::sync::Arc;

static HEADER_CONTENT_SHA256: HeaderName = HeaderName::from_static("x-content-sha256");

/// 构建 NSH 服务端更新与吊销列表 HTTP 路由（挂载于 `prefix` 下）：
/// - `GET {prefix}/updates/{app_id}/{channel}/latest.json`
/// - `GET {prefix}/updates/{app_id}/{channel}/latest.json.sig`
/// - `GET {prefix}/updates/{app_id}/{channel}/notes.<locale>.md`
/// - `GET {prefix}/updates/{app_id}/{channel}/assets/{file_name}`
/// - `GET {prefix}/revocations/{app_id}/revocations.json`
pub(crate) fn router(handle: Arc<NshHandle>) -> Router {
    let base = handle.prefix().trim_end_matches('/');
    Router::new()
        .route(
            &format!("{base}/updates/{{app_id}}/{{channel}}/{{file}}"),
            get(channel_file),
        )
        .route(
            &format!("{base}/updates/{{app_id}}/{{channel}}/assets/{{file_name}}"),
            get(download_asset),
        )
        .route(
            &format!("{base}/revocations/{{app_id}}/revocations.json"),
            get(revocation_list),
        )
        .with_state(handle)
}

async fn channel_file(
    State(handle): State<Arc<NshHandle>>,
    Path((app_id, channel, file)): Path<(String, String, String)>,
) -> Result<Response, AppErr> {
    if file == "latest.json" {
        return latest_manifest(handle, &app_id, &channel).await;
    }
    if file == "latest.json.sig" {
        return latest_manifest_sig(handle, &app_id, &channel).await;
    }
    if let Some(locale) = file
        .strip_prefix("notes.")
        .and_then(|rest| rest.strip_suffix(".md"))
        .filter(|loc| !loc.is_empty())
    {
        return localized_notes(handle, &app_id, &channel, locale).await;
    }
    Err(AppErr::not_found())
}

async fn latest_manifest(
    handle: Arc<NshHandle>,
    app_id: &str,
    channel: &str,
) -> Result<Response, AppErr> {
    let signed = handle
        .build_signed_manifest(app_id, channel)
        .await?
        .ok_or_else(AppErr::not_found)?;
    let mut resp = (StatusCode::OK, signed.json_bytes).into_response();
    resp.headers_mut().insert(
        CONTENT_TYPE,
        HeaderValue::from_static("application/json; charset=utf-8"),
    );
    resp.headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    Ok(resp)
}

async fn latest_manifest_sig(
    handle: Arc<NshHandle>,
    app_id: &str,
    channel: &str,
) -> Result<Response, AppErr> {
    let signed = handle
        .build_signed_manifest(app_id, channel)
        .await?
        .ok_or_else(AppErr::not_found)?;
    let sig = signed.signature_base64.ok_or_else(AppErr::not_found)?;
    let mut resp = (StatusCode::OK, sig).into_response();
    resp.headers_mut().insert(
        CONTENT_TYPE,
        HeaderValue::from_static("text/plain; charset=utf-8"),
    );
    resp.headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    Ok(resp)
}

async fn localized_notes(
    handle: Arc<NshHandle>,
    app_id: &str,
    channel: &str,
    locale: &str,
) -> Result<Response, AppErr> {
    let notes = handle
        .localized_notes(app_id, channel, locale)
        .await?
        .ok_or_else(AppErr::not_found)?;
    let mut resp = (StatusCode::OK, notes).into_response();
    resp.headers_mut().insert(
        CONTENT_TYPE,
        HeaderValue::from_static("text/markdown; charset=utf-8"),
    );
    resp.headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    Ok(resp)
}

async fn download_asset(
    State(handle): State<Arc<NshHandle>>,
    Path((app_id, channel, file_name)): Path<(String, String, String)>,
) -> Result<Response, AppErr> {
    let bytes = handle
        .get_asset(&app_id, &channel, &file_name)
        .await?
        .ok_or_else(AppErr::not_found)?;
    let digest = sha256_hex(&bytes);
    let content_type = asset_content_type(&file_name);
    let mut resp = (StatusCode::OK, bytes).into_response();
    resp.headers_mut()
        .insert(CONTENT_TYPE, HeaderValue::from_static(content_type));
    resp.headers_mut().insert(
        CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=31536000, immutable"),
    );
    if let Ok(val) = HeaderValue::from_str(&digest) {
        resp.headers_mut().insert(HEADER_CONTENT_SHA256.clone(), val);
    }
    Ok(resp)
}

async fn revocation_list(
    State(handle): State<Arc<NshHandle>>,
    Path(app_id): Path<String>,
) -> Result<Response, AppErr> {
    let list = handle
        .latest_revocation_list(&app_id)
        .await?
        .ok_or_else(AppErr::not_found)?;
    let body = serde_json::to_vec(&list).map_err(|err| AppErr::internal(err.to_string()))?;
    let mut resp = (StatusCode::OK, body).into_response();
    resp.headers_mut().insert(
        CONTENT_TYPE,
        HeaderValue::from_static("application/json; charset=utf-8"),
    );
    resp.headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    Ok(resp)
}

fn asset_content_type(file_name: &str) -> &'static str {
    let lower = file_name.to_ascii_lowercase();
    if lower.ends_with(".nshpkg") {
        "application/vnd.nsh.package"
    } else if lower.ends_with(".tar.gz") || lower.ends_with(".tgz") {
        "application/gzip"
    } else if lower.ends_with(".zip") {
        "application/zip"
    } else if lower.ends_with(".zst") || lower.ends_with(".patch") {
        "application/zstd"
    } else if lower.ends_with(".dmg") {
        "application/x-apple-diskimage"
    } else if lower.ends_with(".apk") {
        "application/vnd.android.package-archive"
    } else {
        "application/octet-stream"
    }
}
