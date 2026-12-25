//! 自研静态文件目录服务 `ServeDir`：内置 `ConfinedBackend` 防 symlink 逃逸、ETag / `If-None-Match` /
//! `If-Modified-Since`、RFC 9110 单段 Range（206/416）与 `.br`/`.zst`/`.gz` 预压缩协商。

use super::ConfinedBackend;
use super::serve_dir_io::{
    FileStreamBody, apply_common_headers, decode_path, directory_redirect, is_not_modified_since,
    mtime_etag, parse_accept_encodings,
};
use super::spa_etag::matches_if_none_match;
use kxed_core::http::header::{
    ACCEPT_RANGES, ALLOW, CONTENT_LENGTH, CONTENT_RANGE, CONTENT_TYPE, RANGE,
};
use kxed_core::http::range::{RangeError, parse_single_range};
use kxed_core::http::response::IntoResponse;
use kxed_core::http::{Body, HeaderMap, HeaderValue, Method, Request, Response, StatusCode};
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
        let Ok(resolved) = ConfinedBackend::confine(&self.root, candidate).await else {
            return StatusCode::NOT_FOUND.into_response();
        };
        let Ok(meta) = tokio::fs::metadata(&resolved).await else {
            return StatusCode::NOT_FOUND.into_response();
        };
        let target = if meta.is_dir() {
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
            let index = resolved.join("index.html");
            match ConfinedBackend::confine(&self.root, index).await {
                Ok(p) => p,
                Err(_) => return StatusCode::NOT_FOUND.into_response(),
            }
        } else {
            resolved
        };
        self.serve_file(target, method, req.headers()).await
    }

    async fn serve_file(
        &self,
        orig_path: PathBuf,
        method: Method,
        req_headers: &HeaderMap,
    ) -> Response {
        let mime = mime_guess::from_path(&orig_path).first_or_octet_stream();
        let content_type = HeaderValue::from_str(mime.as_ref())
            .unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream"));

        let (actual_path, content_encoding, vary_encoding) =
            self.negotiate_precompressed(&orig_path, req_headers).await;

        let Ok(meta) = tokio::fs::metadata(&actual_path).await else {
            return StatusCode::NOT_FOUND.into_response();
        };
        if !meta.is_file() {
            return StatusCode::NOT_FOUND.into_response();
        }

        let total_len = meta.len();
        let modified = meta.modified().ok();
        let etag = mtime_etag(total_len, modified);

        if matches_if_none_match(req_headers, &etag) || is_not_modified_since(req_headers, modified)
        {
            let mut res = StatusCode::NOT_MODIFIED.into_response();
            apply_common_headers(
                res.headers_mut(),
                &etag,
                modified,
                content_encoding,
                vary_encoding,
            );
            return res;
        }

        let range = match req_headers.get(RANGE).and_then(|v| v.to_str().ok()) {
            Some(header) if content_encoding.is_none() => {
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

    async fn negotiate_precompressed(
        &self,
        orig_path: &Path,
        req_headers: &HeaderMap,
    ) -> (PathBuf, Option<&'static str>, bool) {
        let any_enabled =
            self.precompressed_br || self.precompressed_zstd || self.precompressed_gzip;
        if !any_enabled {
            return (orig_path.to_path_buf(), None, false);
        }
        let accepted = parse_accept_encodings(req_headers);
        let candidates = [
            ("br", ".br", self.precompressed_br),
            ("zstd", ".zst", self.precompressed_zstd),
            ("gzip", ".gz", self.precompressed_gzip),
        ];
        for (enc, ext, enabled) in candidates {
            if !enabled || !accepted.iter().any(|a| a == enc) {
                continue;
            }
            let mut os = orig_path.as_os_str().to_os_string();
            os.push(ext);
            let candidate = PathBuf::from(os);
            if let Ok(resolved) = ConfinedBackend::confine(&self.root, candidate).await
                && tokio::fs::metadata(&resolved)
                    .await
                    .is_ok_and(|m| m.is_file())
            {
                return (resolved, Some(enc), true);
            }
        }
        (orig_path.to_path_buf(), None, true)
    }
}
