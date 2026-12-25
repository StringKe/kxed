use super::accept::{Encoding, Negotiation, negotiate_encoding};
use super::encode::{brotli_level, compress_response};
use super::imp::{CompressionLayer, should_compress};
use crate::server::{CompressionLevel, CompressionSettings};
use async_compression::Level;
use bytes::Bytes;
use http_body::{Body as HttpBody, Frame};
use kxed_core::http::header::{
    ACCEPT_ENCODING, CONTENT_ENCODING, CONTENT_LENGTH, CONTENT_RANGE, CONTENT_TYPE, VARY,
};
use kxed_core::http::{
    Body, BoxError, HeaderMap, HeaderValue, Method, Request, Response, Router, StatusCode, get,
    head,
};
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};

fn default_settings() -> CompressionSettings {
    CompressionSettings {
        gzip: true,
        br: true,
        zstd: true,
        min_bytes: 64,
        level: CompressionLevel::Default,
        content_types: Arc::from([String::from("text/"), String::from("application/json")]),
    }
}

fn payload() -> String {
    "kxed compression payload repeated text. ".repeat(8)
}

#[test]
fn partial_content_and_content_range_are_not_compressed() {
    let settings = default_settings();

    let res_206 = Response::builder()
        .status(StatusCode::PARTIAL_CONTENT)
        .header(CONTENT_TYPE, "text/plain")
        .body(Body::from(payload()))
        .unwrap();
    assert!(!should_compress(&res_206, &settings, false));

    let res_range = Response::builder()
        .status(StatusCode::OK)
        .header(CONTENT_TYPE, "text/plain")
        .header(CONTENT_RANGE, "bytes 0-99/200")
        .body(Body::from(payload()))
        .unwrap();
    assert!(!should_compress(&res_range, &settings, false));
}

#[test]
fn brotli_default_quality_is_precise_4() {
    assert!(matches!(
        brotli_level(CompressionLevel::Default),
        Level::Precise(4)
    ));
}

#[test]
fn encoding_negotiation_prefers_zstd_handles_wildcard_exclusion_and_identity_refusal() {
    let settings = default_settings();

    let mut headers = HeaderMap::new();
    headers.insert(ACCEPT_ENCODING, HeaderValue::from_static("gzip, br, zstd"));
    assert_eq!(
        negotiate_encoding(&headers, &settings),
        Negotiation::Compress(Encoding::Zstd)
    );

    // br;q=0, * 必须排除 br，选 zstd。
    headers.insert(ACCEPT_ENCODING, HeaderValue::from_static("br;q=0, *"));
    assert_eq!(
        negotiate_encoding(&headers, &settings),
        Negotiation::Compress(Encoding::Zstd)
    );

    // 仅启用 br 与 gzip，br;q=0, * 必须选 gzip。
    let mut no_zstd = settings.clone();
    no_zstd.zstd = false;
    assert_eq!(
        negotiate_encoding(&headers, &no_zstd),
        Negotiation::Compress(Encoding::Gzip)
    );

    // 拒绝 identity 且无可用压缩编码 -> 406。
    let mut gzip_only = settings.clone();
    gzip_only.br = false;
    gzip_only.zstd = false;
    headers.insert(
        ACCEPT_ENCODING,
        HeaderValue::from_static("br, identity;q=0"),
    );
    assert_eq!(
        negotiate_encoding(&headers, &gzip_only),
        Negotiation::NotAcceptable
    );

    // *;q=0 同时拒绝 identity -> 406。
    headers.insert(ACCEPT_ENCODING, HeaderValue::from_static("*;q=0"));
    assert_eq!(
        negotiate_encoding(&headers, &settings),
        Negotiation::NotAcceptable
    );

    // 显式 identity 权重更高时保持未压缩。
    headers.insert(
        ACCEPT_ENCODING,
        HeaderValue::from_static("gzip;q=0.5, identity;q=1.0"),
    );
    assert_eq!(
        negotiate_encoding(&headers, &settings),
        Negotiation::Identity
    );
}

#[tokio::test]
async fn head_response_keeps_vary_accept_encoding_without_compressing_body() {
    let settings = default_settings();
    let app = Router::new()
        .route(
            "/doc",
            head(|| async {
                Response::builder()
                    .status(StatusCode::OK)
                    .header(CONTENT_TYPE, "text/plain")
                    .header(CONTENT_LENGTH, "1024")
                    .body(Body::empty())
                    .unwrap()
            }),
        )
        .layer(CompressionLayer { settings })
        .into_service();

    let res = app
        .call(
            Request::builder()
                .method(Method::HEAD)
                .uri("/doc")
                .header(ACCEPT_ENCODING, "zstd, br, gzip")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(res.status(), StatusCode::OK);
    assert!(res.headers().get(CONTENT_ENCODING).is_none());
    assert_eq!(
        res.headers().get(VARY).and_then(|v| v.to_str().ok()),
        Some("accept-encoding")
    );
}

#[tokio::test]
async fn rejecting_identity_returns_406_with_vary_header() {
    let mut settings = default_settings();
    settings.br = false;
    settings.zstd = false;
    let app = Router::new()
        .route(
            "/doc",
            get(|| async {
                Response::builder()
                    .status(StatusCode::OK)
                    .header(CONTENT_TYPE, "text/plain")
                    .body(Body::from(payload()))
                    .unwrap()
            }),
        )
        .layer(CompressionLayer { settings })
        .into_service();

    let res = app
        .call(
            Request::builder()
                .uri("/doc")
                .header(ACCEPT_ENCODING, "br, identity;q=0")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(res.status(), StatusCode::NOT_ACCEPTABLE);
    assert_eq!(
        res.headers().get(VARY).and_then(|v| v.to_str().ok()),
        Some("accept-encoding")
    );
}

struct TrailerBody {
    data: Option<Bytes>,
    trailers: Option<HeaderMap>,
}

impl HttpBody for TrailerBody {
    type Data = Bytes;
    type Error = BoxError;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        _cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Self::Data>, Self::Error>>> {
        if let Some(data) = self.data.take() {
            return Poll::Ready(Some(Ok(Frame::data(data))));
        }
        if let Some(trailers) = self.trailers.take() {
            return Poll::Ready(Some(Ok(Frame::trailers(trailers))));
        }
        Poll::Ready(None)
    }

    fn size_hint(&self) -> http_body::SizeHint {
        http_body::SizeHint::with_exact(self.data.as_ref().map_or(0, |b| b.len() as u64))
    }
}

#[tokio::test]
async fn compressed_response_preserves_trailers() {
    let mut settings = default_settings();
    settings.level = CompressionLevel::Best;
    let mut trailers = HeaderMap::new();
    trailers.insert("x-checksum", HeaderValue::from_static("sha256=abc"));
    let data = Bytes::from(payload());
    let body = Body::new(TrailerBody {
        data: Some(data),
        trailers: Some(trailers),
    });
    let res = Response::builder()
        .status(StatusCode::OK)
        .header(CONTENT_TYPE, "text/plain")
        .body(body)
        .unwrap();

    let compressed = compress_response(res, Encoding::Zstd, settings.level);
    assert_eq!(
        compressed
            .headers()
            .get(CONTENT_ENCODING)
            .and_then(|v| v.to_str().ok()),
        Some("zstd")
    );

    let mut out_body = compressed.into_body();
    let mut saw_data = false;
    let mut saw_trailer = None;
    while let Some(frame) = std::future::poll_fn(|cx| Pin::new(&mut out_body).poll_frame(cx)).await
    {
        let frame = frame.expect("frame ok");
        match frame.into_data() {
            Ok(chunk) => {
                if !chunk.is_empty() {
                    saw_data = true;
                }
            }
            Err(frame) => {
                if let Ok(map) = frame.into_trailers() {
                    saw_trailer = map
                        .get("x-checksum")
                        .and_then(|v| v.to_str().ok())
                        .map(str::to_owned);
                }
            }
        }
    }
    assert!(saw_data);
    assert_eq!(saw_trailer.as_deref(), Some("sha256=abc"));
}
