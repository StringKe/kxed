//! 自定义协议直读 CAS 共享池（主壳 `kxed-app://localhost/...` 与子应用 `kxed-app://subapp-<id>/...`）及 Origin 级 HTTP 缓存清理。

use http::{Response, StatusCode, header};
use kxed_client_core::ota::{OriginCacheClearer, OriginCachePolicy, OtaError, OtaManager};
use std::sync::Mutex;

/// 直读 `OtaManager` 与 `assets-cas/<sha256>`：支持主应用与子应用独立隔离 Origin。
pub fn serve_webview_request(ota: &OtaManager, uri_str: &str) -> Response<Vec<u8>> {
    let parsed = uri_str.parse::<http::Uri>();
    let (host, path) = match &parsed {
        Ok(uri) => (uri.host().unwrap_or("localhost"), uri.path()),
        Err(_) => ("localhost", uri_str),
    };
    let resolved = if let Some(pack_id) = host.strip_prefix("subapp-") {
        ota.resolve_pack_asset(pack_id, path)
    } else {
        ota.resolve_asset(path)
    };
    respond_resolved(resolved)
}

/// 子 WebView 专属协议入口：强制校验请求 host 必须为 `subapp-<expected_app_id>`，防止越权读取宿主或其它子应用资产。
pub fn serve_subapp_request(
    ota: &OtaManager,
    expected_app_id: &str,
    uri_str: &str,
) -> Response<Vec<u8>> {
    let Ok(uri) = uri_str.parse::<http::Uri>() else {
        return forbidden_response("invalid subapp asset uri");
    };
    let expected_host = format!("subapp-{expected_app_id}");
    if uri.host() != Some(expected_host.as_str()) {
        return forbidden_response("subapp cross-origin asset access forbidden");
    }
    respond_resolved(ota.resolve_pack_asset(expected_app_id, uri.path()))
}

fn respond_resolved(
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

fn forbidden_response(msg: &str) -> Response<Vec<u8>> {
    Response::builder()
        .status(StatusCode::FORBIDDEN)
        .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
        .body(msg.as_bytes().to_vec())
        .unwrap_or_else(|_| internal_error())
}

fn internal_error() -> Response<Vec<u8>> {
    Response::builder()
        .status(StatusCode::INTERNAL_SERVER_ERROR)
        .body(Vec::new())
        .expect("empty 500 response")
}

/// A/B 切槽时仅清理当前 Origin 的 HTTP 磁盘缓存，严禁清理 Cookie / LocalStorage / IndexedDB / Keychain。
type EvalHook = Box<dyn Fn(&str) + Send>;

#[derive(Default)]
pub struct WebviewOriginCacheClearer {
    cleared_origins: Mutex<Vec<String>>,
    eval_hook: Mutex<Option<EvalHook>>,
}

impl WebviewOriginCacheClearer {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_eval_hook(hook: impl Fn(&str) + Send + 'static) -> Self {
        Self {
            cleared_origins: Mutex::new(Vec::new()),
            eval_hook: Mutex::new(Some(Box::new(hook))),
        }
    }

    pub fn cleared_origins(&self) -> Vec<String> {
        self.cleared_origins
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

impl OriginCacheClearer for WebviewOriginCacheClearer {
    fn policy(&self) -> OriginCachePolicy {
        OriginCachePolicy::default()
    }

    fn clear_origin_http_cache(&self, origin: &str) -> Result<(), OtaError> {
        self.cleared_origins
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(origin.to_owned());
        if let Some(hook) = self
            .eval_hook
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
        {
            let origin_lit = serde_json::to_string(origin).unwrap_or_else(|_| "\"\"".to_owned());
            let script = format!(
                "(function(target){{if(location.origin===target && window.caches){{caches.keys().then(function(ks){{ks.forEach(function(k){{if(k.indexOf('http')===0)caches.delete(k);}});}});}}}})( {origin_lit} );"
            );
            hook(&script);
        }
        Ok(())
    }
}
