//! `fuzz/` 模糊测试入口：验证无状态 CSRF 同源判定、Origin 白名单比对与请求主机名规范化解析。

use kxed_core::http::header::HOST;
use kxed_core::http::{HeaderMap, HeaderValue, Request, Uri};

/// 判断请求头 `Origin` 是否与请求 `Host`（缺失时回退 URI authority）同源。
pub fn is_same_origin(origin: &HeaderValue, headers: &HeaderMap, uri: &Uri) -> bool {
    kxed_core::is_same_origin(origin, headers, uri)
}

/// 判断请求头 `Origin` 是否逐字节命中配置的白名单 `allowed`。
pub fn is_listed(origin: &HeaderValue, allowed: &[String]) -> bool {
    kxed_core::is_listed(origin, allowed)
}

/// 首行为 `Host` 头（空行代表无该头），次行为请求 URI；验证解析出的规范主机名仅含合法主机名字符或标准方括号 IPv6 且具备重解析幂等性。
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
    let Some(host) = crate::security::guards::host::request_host(&request) else {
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
    assert_eq!(
        crate::security::guards::host::request_host(&again).as_deref(),
        Some(&*host)
    );
    true
}

/// 生成覆盖带端口域名、IPv6 字面量与 HTTP/2 URI authority 的种子语料。
pub fn request_host_seeds() -> Vec<Vec<u8>> {
    vec![
        b"App.Example.com:8443".to_vec(),
        b"[2001:DB8::1]:443".to_vec(),
        b"\nhttps://api.example.com:9000/orders".to_vec(),
    ]
}
