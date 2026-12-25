use crate::delivery::crypto::sha256_hex;
use crate::delivery::{DeliveryHandle, SparkleAppcastOptions};
use bytes::Bytes;
use kxed_core::AppErr;
use kxed_core::http::extract::{Path, State};
use kxed_core::http::header::{CACHE_CONTROL, CONTENT_TYPE, ETAG, IF_NONE_MATCH};
use kxed_core::http::response::{IntoResponse, Response};
use kxed_core::http::{HeaderMap, HeaderName, HeaderValue, Router, StatusCode, get};
use std::sync::Arc;

static HEADER_CONTENT_SHA256: HeaderName = HeaderName::from_static("x-content-sha256");

/// 构建通用交付与吊销控制面 HTTP 路由（使用 `handle.prefix()` 作为前缀，默认 `/_delivery`）。
/// 暴露清单、分离签名、Tauri Updater 投影、多语言 notes、不可变资产下载、分包与吊销列表接口。
pub fn router(handle: Arc<DeliveryHandle>) -> Router {
    let prefix = handle.prefix().to_owned();
    router_with_prefix(handle, &prefix)
}

/// 使用自定义前缀挂载通用交付与吊销控制面 HTTP 路由（供 `NshPlugin` 在 `/_nsh` 复用共享 `DeliveryHandle`）。
pub fn router_with_prefix(handle: Arc<DeliveryHandle>, prefix: &str) -> Router {
    let base = prefix.trim_end_matches('/');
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
            &format!("{base}/updates/{{app_id}}/{{channel}}/packs/{{pack_id}}/{{file}}"),
            get(pack_file),
        )
        .route(
            &format!(
                "{base}/updates/{{app_id}}/{{channel}}/packs/{{pack_id}}/assets/{{file_name}}"
            ),
            get(download_pack_asset),
        )
        .route(
            &format!("{base}/revocations/{{app_id}}/{{file}}"),
            get(revocation_file),
        )
        .with_state(handle)
}

async fn channel_file(
    State(handle): State<Arc<DeliveryHandle>>,
    Path((app_id, channel, file)): Path<(String, String, String)>,
    headers: HeaderMap,
) -> Result<Response, AppErr> {
    if file == "latest.json" {
        return latest_manifest(handle, &app_id, &channel, &headers).await;
    }
    if file == "latest.json.sig" {
        return latest_manifest_sig(handle, &app_id, &channel).await;
    }
    if file == "tauri.json" {
        return tauri_manifest(handle, &app_id, &channel, &headers).await;
    }
    if file == "appcast-mac.xml" {
        return sparkle_appcast(handle, &app_id, &channel, &headers).await;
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

async fn pack_file(
    State(handle): State<Arc<DeliveryHandle>>,
    Path((app_id, channel, pack_id, file)): Path<(String, String, String, String)>,
    headers: HeaderMap,
) -> Result<Response, AppErr> {
    if file == "pack.json" || file == "latest.json" {
        let signed = handle
            .build_signed_pack_manifest(&app_id, &channel, &pack_id)
            .await?
            .ok_or_else(AppErr::not_found)?;
        return json_no_cache_response(signed.json_bytes, &headers);
    }
    if file == "pack.json.sig" || file == "latest.json.sig" {
        let signed = handle
            .build_signed_pack_manifest(&app_id, &channel, &pack_id)
            .await?
            .ok_or_else(AppErr::not_found)?;
        let sig = signed.signature_base64.ok_or_else(AppErr::not_found)?;
        return sig_response(sig);
    }
    Err(AppErr::not_found())
}

async fn latest_manifest(
    handle: Arc<DeliveryHandle>,
    app_id: &str,
    channel: &str,
    headers: &HeaderMap,
) -> Result<Response, AppErr> {
    let signed = handle
        .build_signed_manifest(app_id, channel)
        .await?
        .ok_or_else(AppErr::not_found)?;
    json_no_cache_response(signed.json_bytes, headers)
}

async fn latest_manifest_sig(
    handle: Arc<DeliveryHandle>,
    app_id: &str,
    channel: &str,
) -> Result<Response, AppErr> {
    let signed = handle
        .build_signed_manifest(app_id, channel)
        .await?
        .ok_or_else(AppErr::not_found)?;
    let sig = signed.signature_base64.ok_or_else(AppErr::not_found)?;
    sig_response(sig)
}

async fn tauri_manifest(
    handle: Arc<DeliveryHandle>,
    app_id: &str,
    channel: &str,
    headers: &HeaderMap,
) -> Result<Response, AppErr> {
    let json_bytes = handle
        .build_tauri_updater_json(app_id, channel, None)
        .await?
        .ok_or_else(AppErr::not_found)?;
    json_no_cache_response(json_bytes, headers)
}

async fn sparkle_appcast(
    handle: Arc<DeliveryHandle>,
    app_id: &str,
    channel: &str,
    headers: &HeaderMap,
) -> Result<Response, AppErr> {
    let xml = handle
        .build_sparkle_appcast_xml(app_id, channel, &SparkleAppcastOptions::new(app_id))
        .await?
        .ok_or_else(AppErr::not_found)?;
    let etag = format!("\"{}\"", sha256_hex(&xml));
    if headers
        .get(IF_NONE_MATCH)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|raw| raw.trim() == etag)
    {
        return Ok(StatusCode::NOT_MODIFIED.into_response());
    }
    let mut resp = (StatusCode::OK, xml).into_response();
    resp.headers_mut().insert(
        CONTENT_TYPE,
        HeaderValue::from_static("application/xml; charset=utf-8"),
    );
    resp.headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    if let Ok(value) = HeaderValue::from_str(&etag) {
        resp.headers_mut().insert(ETAG, value);
    }
    Ok(resp)
}

async fn localized_notes(
    handle: Arc<DeliveryHandle>,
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
    State(handle): State<Arc<DeliveryHandle>>,
    Path((app_id, channel, file_name)): Path<(String, String, String)>,
    headers: HeaderMap,
) -> Result<Response, AppErr> {
    let (bytes, digest) = handle
        .get_asset_with_sha256(&app_id, &channel, &file_name)
        .await?
        .ok_or_else(AppErr::not_found)?;
    immutable_asset_response(&file_name, bytes, &digest, &headers)
}

async fn download_pack_asset(
    State(handle): State<Arc<DeliveryHandle>>,
    Path((app_id, channel, pack_id, file_name)): Path<(String, String, String, String)>,
    headers: HeaderMap,
) -> Result<Response, AppErr> {
    let (bytes, digest) = handle
        .get_pack_asset_with_sha256(&app_id, &channel, &pack_id, &file_name)
        .await?
        .ok_or_else(AppErr::not_found)?;
    immutable_asset_response(&file_name, bytes, &digest, &headers)
}

async fn revocation_file(
    State(handle): State<Arc<DeliveryHandle>>,
    Path((app_id, file)): Path<(String, String)>,
    headers: HeaderMap,
) -> Result<Response, AppErr> {
    if file != "revocations.json" && file != "revocations.json.sig" {
        return Err(AppErr::not_found());
    }
    let list = handle
        .latest_revocation_list(&app_id)
        .await?
        .ok_or_else(AppErr::not_found)?;
    let body = serde_json::to_vec(&list).map_err(|err| AppErr::internal(err.to_string()))?;
    if file == "revocations.json.sig" {
        // 客户端对 revocations.json 响应体原始字节验签，签名必须覆盖与之逐字节相同的序列化结果。
        let sig = handle
            .sign_payload_base64(&body)
            .ok_or_else(AppErr::not_found)?;
        return sig_response(sig);
    }
    json_no_cache_response(Bytes::from(body), &headers)
}

fn json_no_cache_response(body: Bytes, req_headers: &HeaderMap) -> Result<Response, AppErr> {
    let etag = format!("\"{}\"", sha256_hex(&body));
    if matches_etag(req_headers, &etag) {
        let mut resp = StatusCode::NOT_MODIFIED.into_response();
        resp.headers_mut()
            .insert(CACHE_CONTROL, HeaderValue::from_static("no-cache"));
        if let Ok(val) = HeaderValue::from_str(&etag) {
            resp.headers_mut().insert(ETAG, val);
        }
        return Ok(resp);
    }
    let mut resp = (StatusCode::OK, body).into_response();
    resp.headers_mut().insert(
        CONTENT_TYPE,
        HeaderValue::from_static("application/json; charset=utf-8"),
    );
    resp.headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    if let Ok(val) = HeaderValue::from_str(&etag) {
        resp.headers_mut().insert(ETAG, val);
    }
    Ok(resp)
}

fn sig_response(sig: String) -> Result<Response, AppErr> {
    let mut resp = (StatusCode::OK, sig).into_response();
    resp.headers_mut().insert(
        CONTENT_TYPE,
        HeaderValue::from_static("text/plain; charset=utf-8"),
    );
    resp.headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    Ok(resp)
}

fn immutable_asset_response(
    file_name: &str,
    bytes: Bytes,
    digest: &str,
    req_headers: &HeaderMap,
) -> Result<Response, AppErr> {
    let etag = format!("\"{digest}\"");
    if matches_etag(req_headers, &etag) {
        let mut resp = StatusCode::NOT_MODIFIED.into_response();
        resp.headers_mut().insert(
            CACHE_CONTROL,
            HeaderValue::from_static("public, max-age=31536000, immutable"),
        );
        if let Ok(val) = HeaderValue::from_str(&etag) {
            resp.headers_mut().insert(ETAG, val);
        }
        if let Ok(val) = HeaderValue::from_str(digest) {
            resp.headers_mut()
                .insert(HEADER_CONTENT_SHA256.clone(), val);
        }
        return Ok(resp);
    }

    let content_type = asset_content_type(file_name);
    let mut resp = (StatusCode::OK, bytes).into_response();
    resp.headers_mut()
        .insert(CONTENT_TYPE, HeaderValue::from_static(content_type));
    resp.headers_mut().insert(
        CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=31536000, immutable"),
    );
    if let Ok(val) = HeaderValue::from_str(&etag) {
        resp.headers_mut().insert(ETAG, val);
    }
    if let Ok(val) = HeaderValue::from_str(digest) {
        resp.headers_mut()
            .insert(HEADER_CONTENT_SHA256.clone(), val);
    }
    Ok(resp)
}

fn matches_etag(req_headers: &HeaderMap, expected_etag: &str) -> bool {
    req_headers
        .get(IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|raw| {
            raw.split(',')
                .map(str::trim)
                .any(|tag| tag == expected_etag || tag == "*")
        })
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
    } else if lower.ends_with(".wasm") {
        "application/wasm"
    } else if lower.ends_with(".json") {
        "application/json; charset=utf-8"
    } else {
        "application/octet-stream"
    }
}
