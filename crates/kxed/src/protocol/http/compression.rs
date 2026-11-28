use crate::runtime::CompressionSettings;
use axum::Router as AxumRouter;

/// 挂在公网 router 上、准入计数之内与 operations 端点之外；未启用时原样返回。
#[cfg(not(feature = "compression"))]
pub(crate) fn layer(router: AxumRouter, settings: Option<&CompressionSettings>) -> AxumRouter {
    debug_assert!(
        settings.is_none(),
        "config rejects compression without the feature"
    );
    router
}

/// 挂在公网 router 上、准入计数之内与 operations 端点之外；未启用时原样返回。
#[cfg(feature = "compression")]
pub(crate) fn layer(router: AxumRouter, settings: Option<&CompressionSettings>) -> AxumRouter {
    use crate::runtime::CompressionLevel;
    use tower_http::compression::predicate::{NotForContentType, Predicate, SizeAbove};
    use tower_http::compression::{CompressionLayer, CompressionLevel as Quality};

    let Some(settings) = settings else {
        return router;
    };
    let predicate = SizeAbove::new(settings.min_bytes)
        .and(NotForContentType::SSE)
        .and(NotForContentType::GRPC)
        .and(KnownLength)
        .and(ContentTypes(settings.content_types.clone()));
    let quality = match settings.level {
        CompressionLevel::Default => Quality::Default,
        CompressionLevel::Fastest => Quality::Fastest,
        CompressionLevel::Best => Quality::Best,
    };
    router.layer(
        CompressionLayer::new()
            .gzip(settings.gzip)
            .br(settings.br)
            .zstd(settings.zstd)
            .quality(quality)
            .compress_when(predicate),
    )
}

/// 长度未知的流式响应（NDJSON、长轮询）不压缩：压缩器会攒满块才输出，打乱逐帧到达的时机。
#[cfg(feature = "compression")]
#[derive(Clone, Copy)]
struct KnownLength;

#[cfg(feature = "compression")]
impl tower_http::compression::predicate::Predicate for KnownLength {
    fn should_compress<B: http_body::Body>(&self, response: &axum::http::Response<B>) -> bool {
        response.body().size_hint().exact().is_some()
            || response
                .headers()
                .contains_key(axum::http::header::CONTENT_LENGTH)
    }
}

#[cfg(feature = "compression")]
#[derive(Clone)]
struct ContentTypes(std::sync::Arc<[String]>);

#[cfg(feature = "compression")]
impl tower_http::compression::predicate::Predicate for ContentTypes {
    fn should_compress<B: http_body::Body>(&self, response: &axum::http::Response<B>) -> bool {
        let Some(value) = response
            .headers()
            .get(axum::http::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
        else {
            return false;
        };
        let value = value.trim().to_ascii_lowercase();
        self.0
            .iter()
            .any(|prefix| value.starts_with(prefix.as_str()))
    }
}
