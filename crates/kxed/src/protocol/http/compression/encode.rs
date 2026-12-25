//! 响应体流式压缩编码（gzip / brotli / zstd）。

use super::accept::Encoding;
use crate::protocol::http::compression_body::{BodyBufReader, EncodedBody};
use crate::server::CompressionLevel;
use async_compression::Level;
use async_compression::tokio::bufread::{BrotliEncoder, GzipEncoder, ZstdEncoder};
use kxed_core::http::header::{ACCEPT_RANGES, CONTENT_ENCODING, CONTENT_LENGTH};
use kxed_core::http::{Body, Response};

/// RFC 8878 / Chromium 互操作推荐的 zstd 最大解码窗口（2^23 = 8 MiB），对齐旧 tower-http 行为。
const ZSTD_MAX_WINDOW_LOG: u32 = 23;

pub(super) fn brotli_level(level: CompressionLevel) -> Level {
    // brotli 默认级别 11 会占满 CPU，对齐旧 tower-http / NGINX 默认质量 4。
    match level {
        CompressionLevel::Default => Level::Precise(4),
        CompressionLevel::Fastest => Level::Fastest,
        CompressionLevel::Best => Level::Best,
    }
}

pub(super) fn compress_response(
    mut res: Response,
    encoding: Encoding,
    level: CompressionLevel,
) -> Response {
    let headers = res.headers_mut();
    headers.remove(CONTENT_LENGTH);
    headers.remove(ACCEPT_RANGES);
    headers.insert(CONTENT_ENCODING, encoding.header_value());

    let (parts, body) = res.into_parts();
    let reader = BodyBufReader::new(body);
    let compressed =
        match encoding {
            Encoding::Gzip => {
                let gzip_level = match level {
                    CompressionLevel::Default => Level::Default,
                    CompressionLevel::Fastest => Level::Fastest,
                    CompressionLevel::Best => Level::Best,
                };
                Body::new(EncodedBody::new(GzipEncoder::with_quality(
                    reader, gzip_level,
                )))
            }
            Encoding::Br => Body::new(EncodedBody::new(BrotliEncoder::with_quality(
                reader,
                brotli_level(level),
            ))),
            Encoding::Zstd => match level {
                CompressionLevel::Best => {
                    let params = [async_compression::zstd::CParameter::window_log(
                        ZSTD_MAX_WINDOW_LOG,
                    )];
                    Body::new(EncodedBody::new(ZstdEncoder::with_quality_and_params(
                        reader,
                        Level::Best,
                        &params,
                    )))
                }
                CompressionLevel::Default => Body::new(EncodedBody::new(
                    ZstdEncoder::with_quality(reader, Level::Default),
                )),
                CompressionLevel::Fastest => Body::new(EncodedBody::new(
                    ZstdEncoder::with_quality(reader, Level::Fastest),
                )),
            },
        };
    Response::from_parts(parts, compressed)
}
