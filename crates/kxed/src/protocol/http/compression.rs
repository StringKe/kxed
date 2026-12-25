//! 基于 `async-compression` 与 `http_body::Body` 的自研流式 HTTP 响应压缩中间件。
//! `text/event-stream` 与 `application/grpc` 强制绕过不缓冲，长度未知的流式响应不压缩。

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
    use super::super::compression_body::{BodyBufReader, EncodedBody};
    use crate::server::{CompressionLevel, CompressionSettings};
    use async_compression::Level;
    use async_compression::tokio::bufread::{BrotliEncoder, GzipEncoder, ZstdEncoder};
    use http_body::Body as HttpBody;
    use kxed_core::http::header::{
        ACCEPT_ENCODING, ACCEPT_RANGES, CONTENT_ENCODING, CONTENT_LENGTH, CONTENT_TYPE, VARY,
    };
    use kxed_core::http::middleware::{BoxHttpService, Middleware};
    use kxed_core::http::{Body, HeaderMap, HeaderValue, Method, Request, Response};

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Encoding {
        Br,
        Zstd,
        Gzip,
    }

    impl Encoding {
        const fn header_value(self) -> HeaderValue {
            match self {
                Self::Br => HeaderValue::from_static("br"),
                Self::Zstd => HeaderValue::from_static("zstd"),
                Self::Gzip => HeaderValue::from_static("gzip"),
            }
        }

        const fn priority(self) -> u8 {
            match self {
                Self::Br => 3,
                Self::Zstd => 2,
                Self::Gzip => 1,
            }
        }
    }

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
                    let encoding = select_encoding(req.headers(), &settings);
                    let mut res = next.call(req).await;
                    if is_head || !should_compress(&res, &settings) {
                        return res;
                    }
                    ensure_vary_accept_encoding(res.headers_mut());
                    let Some(encoding) = encoding else {
                        return res;
                    };
                    compress_response(res, encoding, settings.level)
                }
            })
        }
    }

    fn should_compress(res: &Response, settings: &CompressionSettings) -> bool {
        let status = res.status();
        if status.is_informational() || status.as_u16() == 204 || status.as_u16() == 304 {
            return false;
        }
        let headers = res.headers();
        if headers.contains_key(CONTENT_ENCODING) {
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
        let known_len = res.body().size_hint().exact().or_else(|| {
            headers
                .get(CONTENT_LENGTH)
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.trim().parse::<u64>().ok())
        });
        known_len.is_some_and(|len| len >= settings.min_bytes)
    }

    fn select_encoding(headers: &HeaderMap, settings: &CompressionSettings) -> Option<Encoding> {
        let mut best: Option<(Encoding, u16)> = None;
        for value in headers.get_all(ACCEPT_ENCODING) {
            let Ok(text) = value.to_str() else {
                continue;
            };
            for item in text.split(',') {
                let mut parts = item.trim().split(';');
                let Some(token) = parts.next().map(|s| s.trim().to_ascii_lowercase()) else {
                    continue;
                };
                let q = parse_q_value(parts);
                if q == 0 {
                    continue;
                }
                let candidate = match token.as_str() {
                    "br" if settings.br => Some(Encoding::Br),
                    "zstd" if settings.zstd => Some(Encoding::Zstd),
                    "gzip" if settings.gzip => Some(Encoding::Gzip),
                    "*" => first_enabled(settings),
                    _ => None,
                };
                if let Some(enc) = candidate {
                    let better = match best {
                        None => true,
                        Some((cur_enc, cur_q)) => {
                            q > cur_q || (q == cur_q && enc.priority() > cur_enc.priority())
                        }
                    };
                    if better {
                        best = Some((enc, q));
                    }
                }
            }
        }
        best.map(|(enc, _)| enc)
    }

    fn first_enabled(settings: &CompressionSettings) -> Option<Encoding> {
        if settings.br {
            Some(Encoding::Br)
        } else if settings.zstd {
            Some(Encoding::Zstd)
        } else if settings.gzip {
            Some(Encoding::Gzip)
        } else {
            None
        }
    }

    fn parse_q_value<'a>(params: impl Iterator<Item = &'a str>) -> u16 {
        for param in params {
            let Some((k, v)) = param.trim().split_once('=') else {
                continue;
            };
            if k.trim().eq_ignore_ascii_case("q") {
                if let Ok(parsed) = v.trim().parse::<f32>() {
                    if !parsed.is_finite() || parsed <= 0.0 {
                        return 0;
                    }
                    return (parsed.min(1.0) * 1000.0).round() as u16;
                }
                return 0;
            }
        }
        1000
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

    fn compress_response(
        mut res: Response,
        encoding: Encoding,
        level: CompressionLevel,
    ) -> Response {
        let level = match level {
            CompressionLevel::Default => Level::Default,
            CompressionLevel::Fastest => Level::Fastest,
            CompressionLevel::Best => Level::Best,
        };
        let headers = res.headers_mut();
        headers.remove(CONTENT_LENGTH);
        headers.remove(ACCEPT_RANGES);
        headers.insert(CONTENT_ENCODING, encoding.header_value());

        let (parts, body) = res.into_parts();
        let reader = BodyBufReader::new(body);
        let compressed = match encoding {
            Encoding::Gzip => Body::new(EncodedBody::new(GzipEncoder::with_quality(reader, level))),
            Encoding::Br => Body::new(EncodedBody::new(BrotliEncoder::with_quality(reader, level))),
            Encoding::Zstd => Body::new(EncodedBody::new(ZstdEncoder::with_quality(reader, level))),
        };
        Response::from_parts(parts, compressed)
    }
}

#[cfg(feature = "compression")]
use imp::CompressionLayer;
