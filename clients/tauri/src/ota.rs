//! `kxed-app://` 自定义协议 A/B 槽热更新加载器、仅清当前 Origin HTTP 缓存实现与底座更新投影消费。

use http::{Response, StatusCode, header};
use kxed_client_core::ota::{
    OriginCacheClearer, OriginCachePolicy, OtaError, OtaManager, RuntimeUpdateProjection,
    TauriPlatformProjection, verify_ed25519_signature,
};
use std::sync::{Arc, Mutex};
use tauri::{Runtime, WebviewWindow};

/// 注册 `kxed-app://` 自定义资产协议：从当前激活槽或内置兜底包读取资产，并按 WebView label 隔离主壳与子应用 Origin。
pub fn register_kxed_app_protocol<R: Runtime>(
    builder: tauri::Builder<R>,
    ota: Arc<OtaManager>,
) -> tauri::Builder<R> {
    builder.register_uri_scheme_protocol("kxed-app", move |ctx, request| {
        serve_ota_uri(&ota, ctx.webview_label(), request.uri())
    })
}

/// 按调用窗口 `webview_label` 与 `kxed-app://` URI 路由主壳或子应用资产，阻止跨 Origin 越权读取。
pub fn serve_ota_uri(ota: &OtaManager, webview_label: &str, uri: &http::Uri) -> Response<Vec<u8>> {
    if let Some(expected_app_id) = webview_label.strip_prefix("subapp-") {
        let expected_host = format!("subapp-{expected_app_id}");
        if uri.host() != Some(expected_host.as_str()) {
            return Response::builder()
                .status(StatusCode::FORBIDDEN)
                .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
                .body(b"subapp cross-origin asset access forbidden".to_vec())
                .unwrap_or_else(|_| internal_error());
        }
        return respond_ota(ota.resolve_pack_asset(expected_app_id, uri.path()));
    }
    if uri.host().is_some_and(|h| h.starts_with("subapp-")) {
        return Response::builder()
            .status(StatusCode::FORBIDDEN)
            .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
            .body(b"main webview cannot read subapp scheme host directly".to_vec())
            .unwrap_or_else(|_| internal_error());
    }
    serve_ota_request(ota, uri.path())
}

/// 供 `kxed-app://` 协议处理器与测试直接复用的请求响应函数。
pub fn serve_ota_request(ota: &OtaManager, path: &str) -> Response<Vec<u8>> {
    respond_ota(ota.resolve_asset(path))
}

fn respond_ota(
    resolved: Result<Option<kxed_client_core::ota::ResolvedAsset>, OtaError>,
) -> Response<Vec<u8>> {
    match resolved {
        Ok(Some(asset)) => Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, asset.content_type)
            .header(header::CACHE_CONTROL, asset.cache_control)
            .header(header::ETAG, asset.etag)
            .header("Content-Security-Policy", asset.csp)
            .body(asset.bytes)
            .unwrap_or_else(|_| internal_error()),
        Ok(None) => Response::builder()
            .status(StatusCode::NOT_FOUND)
            .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
            .body(b"asset not found".to_vec())
            .unwrap_or_else(|_| internal_error()),
        Err(err) => Response::builder()
            .status(StatusCode::BAD_REQUEST)
            .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
            .body(err.to_string().into_bytes())
            .unwrap_or_else(|_| internal_error()),
    }
}

fn internal_error() -> Response<Vec<u8>> {
    Response::builder()
        .status(StatusCode::INTERNAL_SERVER_ERROR)
        .body(Vec::new())
        .expect("empty 500 response")
}

/// 切槽时仅清理当前 Origin 的 HTTP 缓存，严禁调用 `clear_all_browsing_data` 误清 Cookie/LocalStorage/Keychain。
pub struct TauriOriginCacheClearer<R: Runtime> {
    window: Option<WebviewWindow<R>>,
    cleared_history: Mutex<Vec<String>>,
}

impl<R: Runtime> TauriOriginCacheClearer<R> {
    pub fn new(window: Option<WebviewWindow<R>>) -> Self {
        Self {
            window,
            cleared_history: Mutex::new(Vec::new()),
        }
    }

    pub fn cleared_origins(&self) -> Vec<String> {
        self.cleared_history
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

impl<R: Runtime> OriginCacheClearer for TauriOriginCacheClearer<R> {
    fn policy(&self) -> OriginCachePolicy {
        OriginCachePolicy::default()
    }

    fn clear_origin_http_cache(&self, origin: &str) -> Result<(), OtaError> {
        self.cleared_history
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(origin.to_owned());
        if let Some(window) = &self.window {
            // 仅通过当前页面 Cache API / reload 失效 HTTP 资源，严禁调用 clear_all_browsing_data()。
            let origin_lit = serde_json::to_string(origin).unwrap_or_else(|_| "\"\"".to_owned());
            let script = format!(
                "(function(targetOrigin){{if(location.origin===targetOrigin && window.caches){{caches.keys().then(function(keys){{keys.forEach(function(k){{if(k.indexOf('http')===0)caches.delete(k);}});}});}}}})( {origin_lit} );"
            );
            let _ = window.eval(&script);
        }
        Ok(())
    }
}

/// 消费服务端 `/_delivery` 输出的 Tauri Updater 兼容投影 JSON，提取并验证当前平台条目。
pub fn consume_runtime_update_projection(
    projection_json: &[u8],
    target_key: &str,
    public_key_base64: Option<&str>,
) -> Result<Option<(String, TauriPlatformProjection)>, OtaError> {
    let proj: RuntimeUpdateProjection = serde_json::from_slice(projection_json)
        .map_err(|err| OtaError::InvalidInput(format!("invalid updater projection: {err}")))?;
    let Some(entry) = proj.platforms.get(target_key).cloned() else {
        return Ok(None);
    };
    if let Some(pk) = public_key_base64 {
        let canonical = format!("{}:{}:{}", proj.version, target_key, entry.url);
        verify_ed25519_signature(pk, canonical.as_bytes(), &entry.signature)?;
    }
    Ok(Some((proj.version, entry)))
}
