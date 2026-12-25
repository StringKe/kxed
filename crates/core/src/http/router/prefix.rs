//! 路由嵌套前缀段数计算与 URI 前缀剥离中间件。

use super::super::body::{OriginalUri, Request};
use super::super::middleware::{BoxHttpService, Middleware};
use http::Uri;

/// 计算路径前缀的段数（如 `"/api"` -> 1，`"/t/{tenant}"` -> 2，`"/"` -> 0）。
pub fn count_prefix_segments(prefix: &str) -> usize {
    prefix
        .trim_matches('/')
        .split('/')
        .filter(|s| !s.is_empty())
        .count()
}

/// 按段数剥离请求路径前缀，保留尾斜杠语义；剥离后为空时返回 `"/"`。
pub fn strip_prefix_segments(path: &str, segment_count: usize) -> &str {
    if segment_count == 0 {
        return path;
    }
    let mut rest = path;
    for _ in 0..segment_count {
        rest = rest.strip_prefix('/').unwrap_or(rest);
        match rest.find('/') {
            Some(idx) => rest = &rest[idx..],
            None => return "/",
        }
    }
    if rest.is_empty() { "/" } else { rest }
}

/// 剥离请求 URI 的前 `segment_count` 段并保留查询串；若尚未记录 `OriginalUri`，先保存原始 URI。
pub fn strip_request_uri_prefix(req: &mut Request, segment_count: usize) {
    if req.extensions().get::<OriginalUri>().is_none() {
        let uri = req.uri().clone();
        req.extensions_mut().insert(OriginalUri(uri));
    }
    if segment_count == 0 {
        return;
    }
    let stripped = strip_prefix_segments(req.uri().path(), segment_count);
    let pq = match req.uri().query() {
        Some(q) => format!("{stripped}?{q}"),
        None => stripped.to_owned(),
    };
    if let Ok(parsed) = pq.parse() {
        let mut parts = req.uri().clone().into_parts();
        parts.path_and_query = Some(parsed);
        if let Ok(uri) = Uri::from_parts(parts) {
            *req.uri_mut() = uri;
        }
    }
}

pub(super) struct StripPrefixMiddleware {
    pub(super) segment_count: usize,
}

impl Middleware for StripPrefixMiddleware {
    fn wrap(&self, next: BoxHttpService) -> BoxHttpService {
        let segment_count = self.segment_count;
        BoxHttpService::from_fn(move |mut req: Request| {
            let next = next.clone();
            async move {
                strip_request_uri_prefix(&mut req, segment_count);
                next.call(req).await
            }
        })
    }
}
