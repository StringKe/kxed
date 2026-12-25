//! SSE 防缓冲入口自检：核对响应头含 `text/event-stream`、`no-cache`/`no-transform` 且未被压缩或反向代理缓冲。

use super::classify::{detect_edge_or_proxy, has_cdn_headers};
use super::client::RawResponse;
use super::{IngressCheck, Layer};

const CHECK_NAME: &str = "ingress_sse_stream";

pub(crate) fn evaluate_sse_stream(
    sse_path: &str,
    result: &Result<RawResponse, String>,
) -> IngressCheck {
    let resp = match result {
        Ok(resp) => resp,
        Err(error) => {
            return IngressCheck::fail(
                CHECK_NAME,
                Layer::Network,
                format!("SSE probe on {sse_path} failed: {error}"),
                "verify the SSE endpoint is reachable over HTTP/1.1 and TLS SNI matches the origin cert",
            );
        }
    };
    if resp.status == 404 {
        return IngressCheck::fail(
            CHECK_NAME,
            Layer::App,
            format!("GET {sse_path} returned HTTP 404"),
            "verify --sse-path matches LivecellPlugin stream route (default /_livecell/stream) and nginx forwards this location",
        );
    }
    if resp.status >= 500 {
        let layer = if has_cdn_headers(resp) {
            Layer::Cdn
        } else {
            Layer::Proxy
        };
        return IngressCheck::fail(
            CHECK_NAME,
            layer,
            format!(
                "GET {sse_path} returned HTTP {} during SSE probe",
                resp.status
            ),
            "check upstream listener, proxy_read_timeout, and CDN origin configuration for SSE path",
        );
    }
    if resp.status != 200 {
        return IngressCheck::fail(
            CHECK_NAME,
            detect_edge_or_proxy(resp),
            format!(
                "GET {sse_path} returned HTTP {} instead of 200 OK",
                resp.status
            ),
            "ensure SSE endpoint returns 200 text/event-stream and proxy does not redirect or block it",
        );
    }
    let content_type = resp.header("content-type").unwrap_or("");
    let is_event_stream = content_type
        .split(';')
        .next()
        .is_some_and(|media| media.trim().eq_ignore_ascii_case("text/event-stream"));
    if !is_event_stream {
        return IngressCheck::fail(
            CHECK_NAME,
            detect_edge_or_proxy(resp),
            format!(
                "GET {sse_path} returned Content-Type {content_type:?} instead of text/event-stream"
            ),
            "ensure upstream emits Content-Type: text/event-stream; charset=utf-8 and proxy does not rewrite it",
        );
    }
    if let Some(encoding) = resp
        .header("content-encoding")
        .map(str::trim)
        .filter(|value| !value.is_empty() && !value.eq_ignore_ascii_case("identity"))
    {
        return IngressCheck::fail(
            CHECK_NAME,
            detect_edge_or_proxy(resp),
            format!("GET {sse_path} has Content-Encoding: {encoding}, which buffers SSE chunks"),
            "disable gzip/brotli compression on SSE routes (`gzip off;`) and keep `Cache-Control: no-cache, no-transform`",
        );
    }
    if let Some(buffering) = resp
        .header("x-accel-buffering")
        .map(str::trim)
        .filter(|value| !value.is_empty() && !value.eq_ignore_ascii_case("no"))
    {
        return IngressCheck::fail(
            CHECK_NAME,
            Layer::Proxy,
            format!("GET {sse_path} returned X-Accel-Buffering: {buffering} instead of no"),
            "set `X-Accel-Buffering: no` or configure `proxy_buffering off;` on the SSE location",
        );
    }
    let no_cache = resp.header_contains_token("cache-control", "no-cache")
        || resp.header_contains_token("cache-control", "no-store");
    if !no_cache {
        return IngressCheck::fail(
            CHECK_NAME,
            detect_edge_or_proxy(resp),
            format!(
                "GET {sse_path} missing no-cache/no-store in Cache-Control ({:?})",
                resp.header("cache-control").unwrap_or("")
            ),
            "set `Cache-Control: no-cache, no-transform` and disable CDN caching on the SSE path",
        );
    }
    IngressCheck::pass(
        CHECK_NAME,
        format!("GET {sse_path} returned text/event-stream with anti-buffering headers"),
    )
}
