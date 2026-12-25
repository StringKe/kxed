//! 编译期内嵌静态资产辅助（配合 `include_bytes!` 使用）：零磁盘依赖，内置 blake3 强 ETag、304 条件协商、HEAD 空体与常见 MIME 推断。

use axum::body::Body;
use axum::http::header::{CACHE_CONTROL, CONTENT_LENGTH, CONTENT_TYPE, ETAG, IF_NONE_MATCH};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode};
use axum::response::Response;
use std::collections::HashMap;
use std::sync::Arc;

const DEFAULT_CACHE_CONTROL: HeaderValue = HeaderValue::from_static("public, max-age=3600");
const IMMUTABLE_CACHE_CONTROL: HeaderValue =
    HeaderValue::from_static("public, max-age=31536000, immutable");

/// 单个编译期内嵌的静态资产，构造期一次性计算 blake3 强 ETag。
#[derive(Clone, Debug)]
pub struct EmbeddedAsset {
    bytes: &'static [u8],
    content_type: HeaderValue,
    etag: HeaderValue,
    cache_control: HeaderValue,
}

impl EmbeddedAsset {
    /// 以显式 `content_type` 构造内嵌静态资产。
    pub fn new(bytes: &'static [u8], content_type: &'static str) -> Self {
        let hash = blake3::hash(bytes).to_hex();
        let etag = HeaderValue::from_str(&format!("\"{}\"", &hash.as_str()[..32]))
            .expect("hex etag is a valid header value");
        let content_type = HeaderValue::from_str(content_type)
            .unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream"));
        Self {
            bytes,
            content_type,
            etag,
            cache_control: DEFAULT_CACHE_CONTROL,
        }
    }

    /// 根据文件扩展名推断常见 MIME 类型构造内嵌资产，未知扩展名回退 `application/octet-stream`。
    pub fn from_path(path: &str, bytes: &'static [u8]) -> Self {
        Self::new(bytes, mime_from_path(path))
    }

    /// 覆盖默认 `Cache-Control` 响应头。
    pub fn with_cache_control(mut self, value: &'static str) -> Self {
        if let Ok(header) = HeaderValue::from_str(value) {
            self.cache_control = header;
        }
        self
    }

    /// 标记为内容寻址强缓存资源（`public, max-age=31536000, immutable`）。
    pub fn immutable(mut self) -> Self {
        self.cache_control = IMMUTABLE_CACHE_CONTROL;
        self
    }

    pub fn etag(&self) -> &str {
        self.etag.to_str().unwrap_or_default()
    }

    pub fn content_type(&self) -> &str {
        self.content_type.to_str().unwrap_or_default()
    }

    /// 构造 GET/HEAD 响应，支持强/弱 `If-None-Match` 304 协商。
    pub fn response_for(&self, method: &Method, headers: &HeaderMap) -> Response {
        if matches_if_none_match(headers, self.etag()) {
            return Response::builder()
                .status(StatusCode::NOT_MODIFIED)
                .header(ETAG, self.etag.clone())
                .header(CACHE_CONTROL, self.cache_control.clone())
                .body(Body::empty())
                .expect("304 response headers are valid");
        }
        let body = if *method == Method::HEAD {
            Body::empty()
        } else {
            Body::from(self.bytes)
        };
        Response::builder()
            .status(StatusCode::OK)
            .header(CONTENT_TYPE, self.content_type.clone())
            .header(CONTENT_LENGTH, self.bytes.len())
            .header(ETAG, self.etag.clone())
            .header(CACHE_CONTROL, self.cache_control.clone())
            .body(body)
            .expect("embedded asset response headers are valid")
    }
}

/// 多文件内嵌静态资产集合，可通过 `Router::embedded_assets(prefix, assets)` 一次性挂载。
#[derive(Clone, Default)]
pub struct EmbeddedAssets {
    files: Arc<HashMap<String, EmbeddedAsset>>,
    index_fallback: Option<String>,
}

impl EmbeddedAssets {
    pub fn new() -> Self {
        Self::default()
    }

    /// 按路径注册内嵌文件并自动推断 MIME（路径前导 `/` 可省略）。
    pub fn file(self, path: &str, bytes: &'static [u8]) -> Self {
        let asset = EmbeddedAsset::from_path(path, bytes);
        self.file_with(path, asset)
    }

    /// 按路径注册自定义配置的 [`EmbeddedAsset`]。
    pub fn file_with(mut self, path: &str, asset: EmbeddedAsset) -> Self {
        let key = normalize_asset_key(path);
        Arc::make_mut(&mut self.files).insert(key, asset);
        self
    }

    /// 未命中具体文件时回退到指定内嵌资产（如 `"index.html"`），适用于内嵌 SPA。
    pub fn with_index_fallback(mut self, path: &str) -> Self {
        self.index_fallback = Some(normalize_asset_key(path));
        self
    }

    /// 按相对路径查找资产；拒绝包含 `..` 或空字节的遍历路径。
    pub fn get(&self, path: &str) -> Option<&EmbeddedAsset> {
        let key = sanitize_lookup(path)?;
        self.files.get(key).or_else(|| {
            if key.is_empty() {
                self.index_fallback
                    .as_deref()
                    .and_then(|fb| self.files.get(fb))
            } else {
                None
            }
        })
    }

    pub(crate) fn resolve_with_fallback(&self, path: &str) -> Option<&EmbeddedAsset> {
        let key = sanitize_lookup(path)?;
        self.files.get(key).or_else(|| {
            self.index_fallback
                .as_deref()
                .and_then(|fb| self.files.get(fb))
        })
    }
}

fn normalize_asset_key(path: &str) -> String {
    path.trim_start_matches('/').to_owned()
}

fn sanitize_lookup(path: &str) -> Option<&str> {
    let trimmed = path.trim_start_matches('/');
    if trimmed.contains('\0') || trimmed.split('/').any(|seg| seg == "..") {
        return None;
    }
    Some(trimmed)
}

fn matches_if_none_match(headers: &HeaderMap, etag: &str) -> bool {
    let bare = etag.strip_prefix("W/").unwrap_or(etag);
    for value in headers.get_all(IF_NONE_MATCH) {
        let Ok(text) = value.to_str() else {
            continue;
        };
        for item in text.split(',').map(str::trim) {
            if item == "*" || item.strip_prefix("W/").unwrap_or(item) == bare {
                return true;
            }
        }
    }
    false
}

fn mime_from_path(path: &str) -> &'static str {
    let ext = path
        .rsplit('.')
        .next()
        .filter(|_| path.contains('.'))
        .unwrap_or_default();
    match ext.to_ascii_lowercase().as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "json" => "application/json; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        "wasm" => "application/wasm",
        "txt" => "text/plain; charset=utf-8",
        "xml" => "application/xml; charset=utf-8",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::to_bytes;

    #[tokio::test]
    async fn embedded_asset_supports_etag_304_head_and_mime_inference() {
        let asset = EmbeddedAsset::from_path("app.js", b"console.log(1);").immutable();
        assert_eq!(asset.content_type(), "text/javascript; charset=utf-8");

        let resp = asset.response_for(&Method::GET, &HeaderMap::new());
        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(
            resp.headers().get(CACHE_CONTROL).unwrap(),
            IMMUTABLE_CACHE_CONTROL
        );
        let etag = resp
            .headers()
            .get(ETAG)
            .unwrap()
            .to_str()
            .unwrap()
            .to_owned();
        let body = to_bytes(resp.into_body(), 1024).await.unwrap();
        assert_eq!(&body[..], b"console.log(1);");

        let mut cond = HeaderMap::new();
        cond.insert(IF_NONE_MATCH, HeaderValue::from_str(&etag).unwrap());
        let not_mod = asset.response_for(&Method::GET, &cond);
        assert_eq!(not_mod.status(), StatusCode::NOT_MODIFIED);
        assert!(
            to_bytes(not_mod.into_body(), 1024)
                .await
                .unwrap()
                .is_empty()
        );

        let head = asset.response_for(&Method::HEAD, &HeaderMap::new());
        assert_eq!(head.status(), StatusCode::OK);
        assert!(to_bytes(head.into_body(), 1024).await.unwrap().is_empty());
    }

    #[test]
    fn embedded_assets_rejects_traversal_and_supports_index_fallback() {
        let assets = EmbeddedAssets::new()
            .file("index.html", b"<h1>ok</h1>")
            .file("/css/main.css", b"body{}")
            .with_index_fallback("index.html");
        assert!(assets.get("css/main.css").is_some());
        assert!(assets.get("../secret").is_none());
        assert!(assets.get("a/../b").is_none());
        assert!(assets.resolve_with_fallback("missing/route").is_some());
    }
}
