//! `fuzz/` 的入口：转调 CSRF 同源判定、Origin 白名单比对与请求主机名解析。

use axum::http::header::HOST;
use axum::http::{HeaderMap, HeaderValue, Request, Uri};

/// `Origin` 与请求的 `Host`（缺省时取 URI authority）是否同源。
pub fn same_origin(origin: &HeaderValue, headers: &HeaderMap, uri: &Uri) -> bool {
    crate::same_origin::same_origin(origin, headers, uri)
}

/// `Origin` 是否逐字节命中配置的白名单。
pub fn listed(origin: &HeaderValue, allowed: &[String]) -> bool {
    crate::same_origin::listed(origin, allowed)
}

/// 第一行是 `Host` 头（空行表示没有），第二行是请求 URI。接受的主机名只含小写主机名字符或是带方括号的规范 IPv6，
/// 拼出的 `https://<host>/` 不会指向别的站点；它作为 `Host` 再解析一次结果不变。
pub fn request_host(data: &[u8]) -> bool {
    let mut lines = data.splitn(2, |byte| *byte == b'\n');
    let mut request = Request::new(());
    let host_line = lines.next().filter(|line| !line.is_empty());
    if let Some(Ok(host)) = host_line.map(HeaderValue::from_bytes) {
        request.headers_mut().insert(HOST, host);
    }
    if let Some(Ok(uri)) = lines.next().map(Uri::try_from) {
        *request.uri_mut() = uri;
    }
    let Some(host) = crate::host::request_host(&request) else {
        return false;
    };
    match host
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
    {
        Some(inner) => {
            let address: std::net::Ipv6Addr = inner.parse().expect("bracketed IPv6");
            assert_eq!(address.to_string(), inner);
        }
        None => assert!(host.bytes().all(|byte| byte.is_ascii_lowercase()
            || byte.is_ascii_digit()
            || b"._-".contains(&byte))),
    }
    let mut again = Request::new(());
    let value = HeaderValue::from_str(&host).expect("an accepted host is a header value");
    again.headers_mut().insert(HOST, value);
    assert_eq!(crate::host::request_host(&again).as_deref(), Some(&*host));
    true
}

pub fn request_host_seeds() -> Vec<Vec<u8>> {
    vec![
        b"App.Example.com:8443".to_vec(),
        b"[2001:DB8::1]:443".to_vec(),
        b"\nhttps://api.example.com:9000/orders".to_vec(),
    ]
}
