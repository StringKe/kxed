//! 带 Cookie 的写请求要证明来源是自己：`Sec-Fetch-Site` 与 `Origin` 都不在允许集合时拒绝。
//! security 的请求层与 `/_rpc` 用同一份判定，两处不能各写一套。

use super::{RequestScheme, TrustedForwardedHost};
use crate::http::header::{COOKIE, HOST, ORIGIN};
use crate::http::{HeaderMap, HeaderValue, Method, Uri};

const SEC_FETCH_SITE: &str = "sec-fetch-site";

/// 读、跟踪类方法不改变状态，不需要这个判定。
pub fn is_safe(method: &Method) -> bool {
    matches!(
        method,
        &Method::GET | &Method::HEAD | &Method::OPTIONS | &Method::TRACE
    )
}

/// 两者都缺时只放行不带 Cookie 的请求：会话 cookie 名由各 plugin 决定，按名单判定会漏，而带 cookie 的非浏览器客户端可以补发同源 `Origin`。`allowed` 是 `security.cors.allow_origins`。
pub fn accepts(headers: &HeaderMap, uri: &Uri, allowed: &[String]) -> bool {
    accepts_with_scheme(headers, uri, allowed, None)
}

/// 已知边缘请求协议时一并拒绝 HTTPS 连接上的明文 `http://` 降级 Origin，以及重复的 `Origin` / `Sec-Fetch-Site` 头。
pub fn accepts_with_scheme(
    headers: &HeaderMap,
    uri: &Uri,
    allowed: &[String],
    scheme: Option<RequestScheme>,
) -> bool {
    accepts_with_trusted_host(headers, uri, allowed, scheme, None)
}

/// 结合边缘协议与已授信的 `X-Forwarded-Host` 校验跨站写请求来源。
pub fn accepts_with_trusted_host(
    headers: &HeaderMap,
    uri: &Uri,
    allowed: &[String],
    scheme: Option<RequestScheme>,
    trusted_host: Option<&TrustedForwardedHost>,
) -> bool {
    let Some(origin) = single_header(headers, ORIGIN.as_str()) else {
        return false;
    };
    let Some(site) = single_header(headers, SEC_FETCH_SITE) else {
        return false;
    };
    let listed_origin = origin.is_some_and(|origin| is_listed(origin, allowed));
    if let Some(site) = site {
        let site = site.as_bytes();
        return site.eq_ignore_ascii_case(b"same-origin")
            || site.eq_ignore_ascii_case(b"none")
            || listed_origin;
    }
    let Some(origin) = origin else {
        return !headers.contains_key(COOKIE);
    };
    listed_origin || is_same_origin_with_trusted_host(origin, headers, uri, scheme, trusted_host)
}

fn single_header<'a>(headers: &'a HeaderMap, name: &str) -> Option<Option<&'a HeaderValue>> {
    let mut values = headers.get_all(name).iter();
    let first = values.next();
    values.next().is_none().then_some(first)
}

/// `Origin` 是否逐字节等于允许列表里的一项。
pub fn is_listed(origin: &HeaderValue, allowed: &[String]) -> bool {
    allowed
        .iter()
        .any(|candidate| candidate.as_bytes() == origin.as_bytes())
}

/// 只比 host 与端口不比 scheme：入口代理终止 TLS 时 `Origin` 是 https，应用看到的请求是 http。
pub fn is_same_origin(origin: &HeaderValue, headers: &HeaderMap, uri: &Uri) -> bool {
    is_same_origin_with_scheme(origin, headers, uri, None)
}

/// 已确认边缘协议为 HTTPS 时要求 `Origin` 也为 `https`，防止明文子域或中间人借用父域 Cookie 发起同主机降级请求。
pub fn is_same_origin_with_scheme(
    origin: &HeaderValue,
    headers: &HeaderMap,
    uri: &Uri,
    scheme: Option<RequestScheme>,
) -> bool {
    is_same_origin_with_trusted_host(origin, headers, uri, scheme, None)
}

/// 结合边缘协议与已授信的 `X-Forwarded-Host` 执行同源判定；无授信转发主机时回退至单值 `Host` 或 URI authority。
pub fn is_same_origin_with_trusted_host(
    origin: &HeaderValue,
    headers: &HeaderMap,
    uri: &Uri,
    scheme: Option<RequestScheme>,
    trusted_host: Option<&TrustedForwardedHost>,
) -> bool {
    let Some(origin) = origin
        .to_str()
        .ok()
        .and_then(|value| url::Url::parse(value).ok())
    else {
        return false;
    };
    if !matches!(origin.scheme(), "http" | "https") {
        return false;
    }
    if scheme == Some(RequestScheme::Https) && origin.scheme() != "https" {
        return false;
    }
    let (Some(origin_host), Some(origin_port)) =
        (origin.host_str(), origin.port_or_known_default())
    else {
        return false;
    };
    let (host, port) = if let Some(forwarded) = trusted_host {
        (forwarded.host_without_port(), forwarded.port())
    } else {
        let authority = single_header(headers, HOST.as_str())
            .flatten()
            .and_then(|value| value.to_str().ok())
            .or_else(|| uri.authority().map(|authority| authority.as_str()));
        let Some(parsed) = authority.and_then(split_authority) else {
            return false;
        };
        parsed
    };
    host.eq_ignore_ascii_case(origin_host)
        && match port {
            Some(port) => port == origin_port,
            None => origin.port().is_none(),
        }
}

fn split_authority(authority: &str) -> Option<(&str, Option<u16>)> {
    let (host, port) = if authority.starts_with('[') {
        let end = authority.find(']')? + 1;
        (&authority[..end], authority[end..].strip_prefix(':'))
    } else {
        match authority.rsplit_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (authority, None),
        }
    };
    match port {
        Some(port) => Some((host, Some(port.parse().ok()?))),
        None => Some((host, None)),
    }
}

#[cfg(test)]
mod tests {
    use super::accepts;
    use crate::http::header::{COOKIE, HOST, ORIGIN};
    use crate::http::{HeaderMap, HeaderValue, Uri};

    fn headers(entries: &[(crate::http::header::HeaderName, &str)]) -> HeaderMap {
        let mut headers = HeaderMap::new();
        for (name, value) in entries {
            headers.insert(name.clone(), HeaderValue::from_str(value).unwrap());
        }
        headers
    }

    #[test]
    fn a_cookie_request_without_any_origin_evidence_is_refused() {
        let request = headers(&[(COOKIE, "sid=1"), (HOST, "app.example.com")]);
        assert!(!accepts(&request, &Uri::from_static("/_rpc/x"), &[]));
    }

    #[test]
    fn a_cookie_request_from_the_same_origin_is_allowed() {
        let request = headers(&[
            (COOKIE, "sid=1"),
            (HOST, "app.example.com"),
            (ORIGIN, "https://app.example.com"),
        ]);
        assert!(accepts(&request, &Uri::from_static("/_rpc/x"), &[]));
    }

    #[test]
    fn a_listed_origin_wins_over_the_host_comparison() {
        let request = headers(&[
            (COOKIE, "sid=1"),
            (HOST, "api.example.com"),
            (ORIGIN, "https://spa.example.com"),
        ]);
        assert!(accepts(
            &request,
            &Uri::from_static("/_rpc/x"),
            &["https://spa.example.com".to_owned()]
        ));
    }

    #[test]
    fn fetch_metadata_decides_before_the_origin_pair() {
        let mut request = headers(&[(COOKIE, "sid=1"), (HOST, "app.example.com")]);
        request.insert("sec-fetch-site", HeaderValue::from_static("cross-site"));
        assert!(!accepts(&request, &Uri::from_static("/_rpc/x"), &[]));
        request.insert("sec-fetch-site", HeaderValue::from_static("same-origin"));
        assert!(accepts(&request, &Uri::from_static("/_rpc/x"), &[]));
        request.append("sec-fetch-site", HeaderValue::from_static("cross-site"));
        assert!(!accepts(&request, &Uri::from_static("/_rpc/x"), &[]));
    }

    #[test]
    fn duplicate_origin_or_http_downgrade_over_https_is_refused() {
        let mut request = headers(&[
            (COOKIE, "sid=1"),
            (HOST, "app.example.com"),
            (ORIGIN, "http://app.example.com"),
        ]);
        assert!(!super::accepts_with_scheme(
            &request,
            &Uri::from_static("/_rpc/x"),
            &[],
            Some(super::RequestScheme::Https)
        ));
        request.insert(ORIGIN, HeaderValue::from_static("https://app.example.com"));
        assert!(super::accepts_with_scheme(
            &request,
            &Uri::from_static("/_rpc/x"),
            &[],
            Some(super::RequestScheme::Https)
        ));
        request.append(ORIGIN, HeaderValue::from_static("https://evil.example.com"));
        assert!(!accepts(&request, &Uri::from_static("/_rpc/x"), &[]));
    }

    #[test]
    fn lan_plain_http_same_origin_without_fetch_metadata_is_allowed_while_null_or_cross_site_is_refused()
     {
        let same_origin = headers(&[
            (COOKIE, "kxed_session=abc"),
            (HOST, "192.168.22.206:18000"),
            (ORIGIN, "http://192.168.22.206:18000"),
        ]);
        assert!(super::accepts_with_scheme(
            &same_origin,
            &Uri::from_static("/account/login"),
            &[],
            Some(super::RequestScheme::Http)
        ));

        let null_origin = headers(&[
            (COOKIE, "kxed_session=abc"),
            (HOST, "192.168.22.206:18000"),
            (ORIGIN, "null"),
        ]);
        assert!(!super::accepts_with_scheme(
            &null_origin,
            &Uri::from_static("/account/login"),
            &[],
            Some(super::RequestScheme::Http)
        ));

        let cross_site = headers(&[
            (COOKIE, "kxed_session=abc"),
            (HOST, "192.168.22.206:18000"),
            (ORIGIN, "http://evil.example:18000"),
        ]);
        assert!(!super::accepts_with_scheme(
            &cross_site,
            &Uri::from_static("/account/login"),
            &[],
            Some(super::RequestScheme::Http)
        ));
    }

    #[test]
    fn trusted_forwarded_host_overrides_internal_host_for_same_origin_checks() {
        let mut req = headers(&[
            (COOKIE, "sid=1"),
            (HOST, "origin.internal:8080"),
            (ORIGIN, "https://app.example.com"),
        ]);
        req.insert(
            "x-forwarded-host",
            HeaderValue::from_static("app.example.com"),
        );
        // 未传入授信转发主机时，仍以 Host 为准，拒绝不匹配的 Origin。
        assert!(!super::accepts_with_trusted_host(
            &req,
            &Uri::from_static("/_livecell"),
            &[],
            Some(super::RequestScheme::Https),
            None
        ));

        let trusted = super::TrustedForwardedHost::from_headers(&req)
            .unwrap()
            .unwrap();
        assert!(super::accepts_with_trusted_host(
            &req,
            &Uri::from_static("/_livecell"),
            &[],
            Some(super::RequestScheme::Https),
            Some(&trusted)
        ));

        // HTTPS 边缘协议下仍拒绝明文降级 Origin。
        req.insert(ORIGIN, HeaderValue::from_static("http://app.example.com"));
        assert!(!super::accepts_with_trusted_host(
            &req,
            &Uri::from_static("/_livecell"),
            &[],
            Some(super::RequestScheme::Https),
            Some(&trusted)
        ));
    }
}
