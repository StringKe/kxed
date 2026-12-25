//! 基于 `async-compression` 与 `http_body::Body` 的自研流式 HTTP 响应压缩中间件。
//! `text/event-stream` 与 `application/grpc` 强制绕过不缓冲，长度未知的流式响应与分段响应（206 / `Content-Range`）不压缩。

#[cfg(feature = "compression")]
mod accept;
#[cfg(feature = "compression")]
mod encode;
#[cfg(all(feature = "compression", test))]
mod tests;

use crate::server::CompressionSettings;
use kxed_core::http::Router;

/// 挂在公网 router 上、准入计数之内与 operations 端点之外；未启用时原样返回。
#[cfg(not(feature = "compression"))]
pub(crate) fn layer(router: Router, settings: Option<&CompressionSettings>) -> Router {
    debug_assert!(
        settings.is_none(),
        "config rejects compression without the feature"
    );
    router
}

/// 挂在公网 router 上、准入计数之内与 operations 端点之外；未启用时原样返回。
#[cfg(feature = "compression")]
pub(crate) fn layer(router: Router, settings: Option<&CompressionSettings>) -> Router {
    let Some(settings) = settings else {
        return router;
    };
    router.layer(CompressionLayer {
        settings: settings.clone(),
    })
}

#[cfg(feature = "compression")]
mod imp {
    use super::accept::{Negotiation, negotiate_encoding};
    use super::encode::compress_response;
    use crate::server::CompressionSettings;
    use http_body::Body as HttpBody;
    use kxed_core::http::header::{
        CONTENT_ENCODING, CONTENT_LENGTH, CONTENT_RANGE, CONTENT_TYPE, VARY,
    };
    use kxed_core::http::middleware::{BoxHttpService, Middleware};
    use kxed_core::http::{Body, HeaderMap, HeaderValue, Method, Request, Response, StatusCode};

    #[derive(Clone)]
    pub(super) struct CompressionLayer {
        pub(super) settings: CompressionSettings,
    }

    impl Middleware for CompressionLayer {
        fn wrap(&self, next: BoxHttpService) -> BoxHttpService {
            let settings = self.settings.clone();
            BoxHttpService::from_fn(move |req: Request| {
                let settings = settings.clone();
                let next = next.clone();
                async move {
                    let is_head = req.method() == Method::HEAD;
                    let negotiation = negotiate_encoding(req.headers(), &settings);
                    let mut res = next.call(req).await;
                    if !should_compress(&res, &settings, is_head) {
                        return res;
                    }
                    ensure_vary_accept_encoding(res.headers_mut());
                    match negotiation {
                        Negotiation::NotAcceptable => {
                            let mut rejected = Response::new(Body::empty());
                            *rejected.status_mut() = StatusCode::NOT_ACCEPTABLE;
                            ensure_vary_accept_encoding(rejected.headers_mut());
                            rejected
                        }
                        Negotiation::Identity => res,
                        Negotiation::Compress(encoding) => {
                            if is_head {
                                return res;
                            }
                            compress_response(res, encoding, settings.level)
                        }
                    }
                }
            })
        }
    }

    pub(super) fn should_compress(
        res: &Response,
        settings: &CompressionSettings,
        is_head: bool,
    ) -> bool {
        let status = res.status();
        if status.is_informational()
            || status == StatusCode::NO_CONTENT
            || status == StatusCode::NOT_MODIFIED
            || status == StatusCode::PARTIAL_CONTENT
        {
            return false;
        }
        let headers = res.headers();
        if headers.contains_key(CONTENT_ENCODING) || headers.contains_key(CONTENT_RANGE) {
            return false;
        }
        let Some(ct) = headers
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .map(|s| s.trim().to_ascii_lowercase())
        else {
            return false;
        };
        if ct.starts_with("text/event-stream") || ct.starts_with("application/grpc") {
            return false;
        }
        if !settings
            .content_types
            .iter()
            .any(|prefix| ct.starts_with(prefix.as_str()))
        {
            return false;
        }
        let header_len = headers
            .get(CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.trim().parse::<u64>().ok());
        let body_len = res.body().size_hint().exact();
        let known_len = if is_head {
            header_len.or(body_len)
        } else {
            body_len.or(header_len)
        };
        known_len.is_some_and(|len| len >= settings.min_bytes)
    }

    fn ensure_vary_accept_encoding(headers: &mut HeaderMap) {
        let already = headers
            .get_all(VARY)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .flat_map(|v| v.split(','))
            .any(|t| {
                let t = t.trim();
                t == "*" || t.eq_ignore_ascii_case("accept-encoding")
            });
        if !already {
            headers.append(VARY, HeaderValue::from_static("accept-encoding"));
        }
    }
}

#[cfg(feature = "compression")]
use imp::CompressionLayer;
