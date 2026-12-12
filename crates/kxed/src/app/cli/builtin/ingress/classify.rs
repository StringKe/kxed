//! 入口自检响应判定与 CDN 边缘层 / 反向代理层 / 应用层三层归因逻辑。

use super::client::{ProbeTarget, RawResponse};
use super::{IngressCheck, Layer};

pub(crate) fn evaluate_http(
    target: &ProbeTarget,
    result: &Result<RawResponse, String>,
) -> IngressCheck {
    match result {
        Ok(resp) if resp.status < 500 => IngressCheck::pass(
            "ingress_http",
            format!("GET {} returned HTTP {}", target.path, resp.status),
        ),
        Ok(resp) => {
            let (layer, hint) = classify_5xx(resp);
            IngressCheck::fail(
                "ingress_http",
                layer,
                format!("GET {} returned HTTP {}", target.path, resp.status),
                hint,
            )
        }
        Err(error) => IngressCheck::fail(
            "ingress_http",
            Layer::Network,
            format!("GET {} failed: {error}", target.path),
            "check DNS resolution, TLS certificate/SNI, CDN origin config, and firewall rules",
        ),
    }
}

pub(crate) fn evaluate_ws_upgrade(
    ws_path: &str,
    result: &Result<RawResponse, String>,
) -> IngressCheck {
    let resp = match result {
        Ok(resp) => resp,
        Err(error) => {
            return IngressCheck::fail(
                "ingress_ws_upgrade",
                Layer::Network,
                format!("WebSocket handshake on {ws_path} failed: {error}"),
                "verify the endpoint is reachable over HTTP/1.1 and TLS SNI matches the origin cert",
            );
        }
    };
    let upgraded = resp.status == 101
        && resp.header_contains_token("upgrade", "websocket")
        && resp.header_contains_token("connection", "upgrade");
    if upgraded {
        return IngressCheck::pass(
            "ingress_ws_upgrade",
            format!("GET {ws_path} upgraded with HTTP 101 Switching Protocols"),
        );
    }
    if resp.status == 403 {
        if resp
            .body_preview
            .contains("http_origin_verification_failed")
        {
            return IngressCheck::fail(
                "ingress_ws_upgrade",
                detect_edge_or_proxy(resp),
                format!("GET {ws_path} returned HTTP 403 (origin verification failed)"),
                "configure CDN/proxy to forward the expected origin_secret_header (e.g. X-Origin-Verify)",
            );
        }
        if is_cdn_block(resp) {
            return IngressCheck::fail(
                "ingress_ws_upgrade",
                Layer::Cdn,
                format!("GET {ws_path} blocked at CDN with HTTP 403"),
                "check CDN WAF rules, origin verify header, and WebSocket behavior policy",
            );
        }
        return IngressCheck::fail(
            "ingress_ws_upgrade",
            Layer::App,
            format!("GET {ws_path} rejected with HTTP 403"),
            "ensure CDN/nginx preserves public Host matching browser Origin (csrf.rs/origin.rs only read Host, not X-Forwarded-Host) and forwards X-Forwarded-Proto: https",
        );
    }
    if resp.status >= 500 {
        let (layer, hint) = classify_ws_5xx(resp);
        return IngressCheck::fail(
            "ingress_ws_upgrade",
            layer,
            format!(
                "GET {ws_path} returned HTTP {} during WebSocket upgrade",
                resp.status
            ),
            hint,
        );
    }
    if resp.status == 404 {
        return IngressCheck::fail(
            "ingress_ws_upgrade",
            Layer::App,
            format!("GET {ws_path} returned HTTP 404"),
            "verify --ws-path matches LivecellPlugin/ws route and nginx forwards this location to kxed",
        );
    }
    let layer = detect_edge_or_proxy(resp);
    IngressCheck::fail(
        "ingress_ws_upgrade",
        layer,
        format!(
            "GET {ws_path} returned HTTP {} instead of 101 Switching Protocols (Upgrade/Connection likely stripped)",
            resp.status
        ),
        "set nginx `proxy_http_version 1.1;`, `proxy_set_header Upgrade $http_upgrade;`, `proxy_set_header Connection $connection_upgrade;` and enable CDN WebSocket forwarding",
    )
}

pub(crate) fn evaluate_origin_host(
    target: &ProbeTarget,
    expected_origin: &str,
    same_origin_ws: &Result<RawResponse, String>,
    cross_origin_ws: &Result<RawResponse, String>,
) -> IngressCheck {
    let default_origin = target.default_origin();
    let origin_matches_host = expected_origin.eq_ignore_ascii_case(&default_origin);
    match (same_origin_ws, cross_origin_ws) {
        (Ok(same), Ok(cross)) if same.status == 101 && cross.status == 403 => IngressCheck::pass(
            "ingress_origin_host",
            format!(
                "same-origin {expected_origin} upgraded (101) and cross-site Origin rejected (403)"
            ),
        ),
        (Ok(same), Ok(cross)) if same.status == 101 && cross.status == 101 => IngressCheck::fail(
            "ingress_origin_host",
            Layer::App,
            "cross-site WebSocket Origin was accepted with HTTP 101",
            "verify proxy does not strip or overwrite Origin and keep SecurityPlugin `security.cors.enforce_websocket_origin = true`",
        ),
        (Ok(same), _) if same.status == 403 => {
            let layer = if !origin_matches_host {
                Layer::App
            } else if has_cdn_headers(same) {
                Layer::Cdn
            } else {
                Layer::Proxy
            };
            IngressCheck::fail(
                "ingress_origin_host",
                layer,
                format!(
                    "same-origin {expected_origin} vs Host {} rejected with HTTP 403",
                    target.authority
                ),
                "forward public Host end-to-end (do not rewrite Host to origin domain; kxed ignores X-Forwarded-Host) or add Origin to security.cors.allow_origins",
            )
        }
        (Ok(same), _) => IngressCheck::fail(
            "ingress_origin_host",
            detect_edge_or_proxy(same),
            format!(
                "cannot verify Origin/Host consistency because WS upgrade returned HTTP {}",
                same.status
            ),
            "fix WebSocket 101 upgrade first so Origin/Host enforcement can be verified",
        ),
        (Err(error), _) => IngressCheck::fail(
            "ingress_origin_host",
            Layer::Network,
            format!("Origin/Host probe failed: {error}"),
            "verify endpoint connectivity before checking Origin/Host consistency",
        ),
    }
}

pub(crate) fn evaluate_proxy_headers(
    target: &ProbeTarget,
    http_res: &Result<RawResponse, String>,
) -> IngressCheck {
    let Ok(resp) = http_res else {
        return IngressCheck::fail(
            "ingress_proxy_headers",
            Layer::Network,
            "skipped proxy header inspection because HTTP request failed",
            "resolve ingress_http connectivity failure first",
        );
    };
    if target.is_https() {
        if let Some(location) = resp.header("location") {
            let downgraded = format!("http://{}/", target.authority);
            let downgraded_bare = format!("http://{}", target.authority);
            if location.starts_with(&downgraded) || location.eq_ignore_ascii_case(&downgraded_bare)
            {
                return IngressCheck::fail(
                    "ingress_proxy_headers",
                    Layer::Proxy,
                    format!("HTTPS entry redirected to plain HTTP Location: {location}"),
                    "forward `X-Forwarded-Proto: https` from nginx and set `security.trusted_proxy.policy = \"forwarded_headers\"` with proxy cidrs",
                );
            }
        }
    }
    let server = resp.header("server").unwrap_or("unknown");
    let edge = if has_cdn_headers(resp) {
        "cdn-detected"
    } else {
        "direct-or-proxy"
    };
    IngressCheck::pass(
        "ingress_proxy_headers",
        format!("proxy header signals consistent (edge={edge}, server={server})"),
    )
}

pub(super) fn has_cdn_headers(resp: &RawResponse) -> bool {
    resp.header("x-amz-cf-id").is_some()
        || resp.header("x-amz-cf-pop").is_some()
        || resp.header("cf-ray").is_some()
        || resp.header("x-served-by").is_some()
        || resp.header("via").is_some_and(|via| {
            let lower = via.to_ascii_lowercase();
            lower.contains("cloudfront")
                || lower.contains("cloudflare")
                || lower.contains("fastly")
                || lower.contains("akamai")
        })
        || resp
            .header("server")
            .is_some_and(|s| s.eq_ignore_ascii_case("cloudfront"))
}

fn is_cdn_block(resp: &RawResponse) -> bool {
    resp.header("server").is_some_and(|s| {
        s.eq_ignore_ascii_case("cloudfront") || s.eq_ignore_ascii_case("cloudflare")
    }) || (has_cdn_headers(resp)
        && resp
            .body_preview
            .to_ascii_lowercase()
            .contains("cloudfront"))
}

pub(super) fn detect_edge_or_proxy(resp: &RawResponse) -> Layer {
    if has_cdn_headers(resp) {
        Layer::Cdn
    } else {
        Layer::Proxy
    }
}

fn classify_5xx(resp: &RawResponse) -> (Layer, &'static str) {
    if is_cdn_block(resp) || (has_cdn_headers(resp) && matches!(resp.status, 502..=504)) {
        (
            Layer::Cdn,
            "check CDN origin domain/port, origin TLS cert & SNI match, and origin timeout",
        )
    } else if matches!(resp.status, 502..=504) {
        (
            Layer::Proxy,
            "check nginx proxy_pass target, kxed process /readyz, and upstream keepalive_timeout (< 30s)",
        )
    } else {
        (
            Layer::App,
            "inspect kxed application logs and run local `doctor` without --url to check plugins",
        )
    }
}

fn classify_ws_5xx(resp: &RawResponse) -> (Layer, &'static str) {
    if has_cdn_headers(resp) {
        (
            Layer::Cdn,
            "CDN returned 5xx on WebSocket upgrade: check origin SNI/certificate match (avoid Edge Function SNI rewrites on WS paths) and origin timeout",
        )
    } else {
        (
            Layer::Proxy,
            "reverse proxy returned 5xx on WebSocket upgrade: verify nginx proxy_pass, proxy_http_version 1.1, proxy_read_timeout, and kxed listener",
        )
    }
}
