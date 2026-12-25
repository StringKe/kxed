//! 自研静态文件目录服务 `ServeDir`：内置 `ConfinedBackend` 防 symlink 逃逸、RFC 9110 条件请求
//! （纳秒级强 ETag、`If-Match`、`If-Unmodified-Since`、`If-None-Match`、`If-Modified-Since`）、
//! 单段 Range（206/416）与 `.br`/`.zst`/`.gz` 预压缩协商。

use super::ConfinedBackend;
use super::serve_dir_io::{
    FileStreamBody, apply_common_headers, decode_path, directory_redirect, evaluate_preconditions,
    mtime_etag, negotiated_precompressed_encodings,
};
use kxed_core::http::header::{
    ACCEPT_RANGES, ALLOW, CONTENT_LENGTH, CONTENT_RANGE, CONTENT_TYPE, IF_RANGE, RANGE,
};
use kxed_core::http::range::{RangeError, parse_single_range};
use kxed_core::http::response::IntoResponse;
use kxed_core::http::{Body, HeaderMap, HeaderValue, Method, Request, Response, StatusCode};
use std::fs::Metadata;
use std::io::SeekFrom;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::fs::File;
use tokio::io::AsyncSeekExt;

#[derive(Clone)]
pub(super) struct ServeDir {
    root: Arc<Path>,
    append_index_html: bool,
    redirect_prefix: Option<String>,
    precompressed_gzip: bool,
    precompressed_br: bool,
    precompressed_zstd: bool,
}

impl ServeDir {
    pub(super) fn new(root: PathBuf) -> Self {
        Self {
            root: root.into(),
            append_index_html: true,
            redirect_prefix: None,
            precompressed_gzip: false,
            precompressed_br: false,
            precompressed_zstd: false,
        }
    }

    pub(super) fn append_index_html_on_directories(mut self, enabled: bool) -> Self {
        self.append_index_html = enabled;
        self
    }

    pub(super) fn redirect_path_prefix(mut self, prefix: String) -> Self {
        self.redirect_prefix = Some(prefix);
        self
    }

    pub(super) fn precompressed_gzip(mut self) -> Self {
        self.precompressed_gzip = true;
        self
    }

    pub(super) fn precompressed_br(mut self) -> Self {
        self.precompressed_br = true;
        self
    }

    pub(super) fn precompressed_zstd(mut self) -> Self {
        self.precompressed_zstd = true;
        self
    }

    fn any_precompressed(&self) -> bool {
        self.precompressed_br || self.precompressed_zstd || self.precompressed_gzip
    }

    pub(super) async fn serve_request(&self, req: Request) -> Response {
        let method = req.method().clone();
        if !matches!(method, Method::GET | Method::HEAD) {
            let mut res = StatusCode::METHOD_NOT_ALLOWED.into_response();
            res.headers_mut()
                .insert(ALLOW, HeaderValue::from_static("GET, HEAD"));
            return res;
        }
        let raw_path = req.uri().path();
        let Some(rel_path) = decode_path(raw_path) else {
            return StatusCode::NOT_FOUND.into_response();
        };
        let candidate = self.root.join(&rel_path);
        let logical_path = match ConfinedBackend::confine(&self.root, candidate.clone()).await {
            Ok(resolved) => match tokio::fs::metadata(&resolved).await {
                Ok(meta) if meta.is_dir() => {
                    if !self.append_index_html {
                        return StatusCode::NOT_FOUND.into_response();
                    }
                    if !raw_path.ends_with('/') {
                        return directory_redirect(
                            self.redirect_prefix.as_deref(),
                            raw_path,
                            req.uri().query(),
                        );
                    }
                    candidate.join("index.html")
                }
                Ok(_) => {
                    if raw_path.ends_with('/') {
                        return StatusCode::NOT_FOUND.into_response();
                    }
                    candidate
                }
                Err(_) => return StatusCode::NOT_FOUND.into_response(),
            },
            Err(_) => {
                if raw_path.ends_with('/') {
                    return StatusCode::NOT_FOUND.into_response();
                }
                // 指向根目录外的逃逸符号链接直接拒绝，不再探测预压缩变体。
                if tokio::fs::symlink_metadata(&candidate).await.is_ok() {
                    return StatusCode::NOT_FOUND.into_response();
                }
                if !self.any_precompressed() {
                    return StatusCode::NOT_FOUND.into_response();
                }
                candidate
            }
        };
        self.serve_file(logical_path, method, req.headers()).await
    }

    async fn serve_file(
        &self,
        logical_path: PathBuf,
        method: Method,
        req_headers: &HeaderMap,
    ) -> Response {
        // 按请求逻辑文件名（而非 symlink 解析后的目标文件名）猜 Content-Type，对齐旧行为。
        let mime = mime_guess::from_path(&logical_path).first_or_octet_stream();
        let content_type = HeaderValue::from_str(mime.as_ref())
            .unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream"));

        let Some((actual_path, meta, content_encoding, vary_encoding)) =
            self.resolve_file_variant(&logical_path, req_headers).await
        else {
            return StatusCode::NOT_FOUND.into_response();
        };

        let total_len = meta.len();
        let modified = meta.modified().ok();
        let etag = mtime_etag(total_len, modified);

        if let Some(status) = evaluate_preconditions(req_headers, &etag, modified) {
            let mut res = status.into_response();
            if status == StatusCode::NOT_MODIFIED {
                apply_common_headers(
                    res.headers_mut(),
                    &etag,
                    modified,
                    content_encoding,
                    vary_encoding,
                );
            }
            return res;
        }

        let range = match req_headers.get(RANGE).and_then(|v| v.to_str().ok()) {
            Some(header)
                if content_encoding.is_none() && if_range_matches(req_headers, &etag, modified) =>
            {
                match parse_single_range(header, total_len) {
                    Ok(r) => Some(r),
                    Err(RangeError::InvalidSyntax) => None,
                    Err(RangeError::Unsatisfiable) => {
                        let mut res = StatusCode::RANGE_NOT_SATISFIABLE.into_response();
                        if let Ok(val) = HeaderValue::from_str(&format!("bytes */{total_len}")) {
                            res.headers_mut().insert(CONTENT_RANGE, val);
                        }
                        return res;
                    }
                }
            }
            _ => None,
        };

        let Ok(mut file) = File::open(&actual_path).await else {
            return StatusCode::NOT_FOUND.into_response();
        };

        let (status, send_len, content_range) = match range {
            Some(r) => {
                if file.seek(SeekFrom::Start(r.start)).await.is_err() {
                    return StatusCode::INTERNAL_SERVER_ERROR.into_response();
                }
                let cr = format!("bytes {}-{}/{total_len}", r.start, r.end);
                (StatusCode::PARTIAL_CONTENT, r.len(), Some(cr))
            }
            None => (StatusCode::OK, total_len, None),
        };

        let body = if method == Method::HEAD {
            Body::empty()
        } else {
            Body::new(FileStreamBody {
                file,
                remaining: send_len,
            })
        };

        let mut res = Response::new(body);
        *res.status_mut() = status;
        let headers = res.headers_mut();
        headers.insert(CONTENT_TYPE, content_type);
        headers.insert(CONTENT_LENGTH, HeaderValue::from(send_len));
        if content_encoding.is_none() {
            headers.insert(ACCEPT_RANGES, HeaderValue::from_static("bytes"));
        }
        if let Some(cr) = content_range
            && let Ok(val) = HeaderValue::from_str(&cr)
        {
            headers.insert(CONTENT_RANGE, val);
        }
        apply_common_headers(headers, &etag, modified, content_encoding, vary_encoding);
        res
    }

    async fn resolve_file_variant(
        &self,
        logical_path: &Path,
        req_headers: &HeaderMap,
    ) -> Option<(PathBuf, Metadata, Option<&'static str>, bool)> {
        let any_enabled = self.any_precompressed();
        if any_enabled {
            let candidates = negotiated_precompressed_encodings(
                req_headers,
                self.precompressed_br,
                self.precompressed_zstd,
                self.precompressed_gzip,
            );
            for (enc, ext) in candidates {
                let mut os = logical_path.as_os_str().to_os_string();
                os.push(ext);
                let candidate = PathBuf::from(os);
                if let Ok(resolved) = ConfinedBackend::confine(&self.root, candidate).await
                    && let Ok(meta) = tokio::fs::metadata(&resolved).await
                    && meta.is_file()
                {
                    return Some((resolved, meta, Some(enc), true));
                }
            }
        }
        let resolved = ConfinedBackend::confine(&self.root, logical_path.to_path_buf())
            .await
            .ok()?;
        let meta = tokio::fs::metadata(&resolved).await.ok()?;
        if !meta.is_file() {
            return None;
        }
        Some((resolved, meta, None, any_enabled))
    }
}

/// 按 RFC 9110 §13.1.5 校验 `If-Range`（强 ETag 或精确 HTTP-date）：缺失时放行 Range，不匹配或非法时返回 `false` 忽略 Range 回退 200 全量。
fn if_range_matches(
    headers: &HeaderMap,
    etag: &HeaderValue,
    modified: Option<std::time::SystemTime>,
) -> bool {
    let mut values = headers.get_all(IF_RANGE).iter();
    let Some(raw) = values.next() else {
        return true;
    };
    if values.next().is_some() {
        return false;
    }
    let Ok(trimmed) = raw.to_str().map(str::trim) else {
        return false;
    };
    if trimmed.starts_with('"') || trimmed.starts_with("W/") {
        if trimmed.starts_with("W/") {
            return false;
        }
        return etag
            .to_str()
            .ok()
            .is_some_and(|ours| !ours.starts_with("W/") && ours == trimmed);
    }
    let Ok(since) = httpdate::parse_http_date(trimmed) else {
        return false;
    };
    let Some(mtime) = modified else {
        return false;
    };
    let mtime_secs = mtime
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .map(|d| d.as_secs());
    let since_secs = since
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .map(|d| d.as_secs());
    matches!((mtime_secs, since_secs), (Some(m), Some(s)) if m == s)
}
