use super::{connect, exchange, Response};
use anyhow::Result;
use std::time::Duration;

const HOST: &str = "127.0.0.1";

/// 故障注入期间 handler 可以合法地等到 request timeout 才应答，读写期限由调用方按被测上限给出。
/// 带 Cookie 的写请求缺 Origin 时 SecurityPlugin 按 CSRF 拒绝，这里与浏览器一样带同源 Origin。
pub(crate) fn request_within(
    port: u16,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    timeout: Duration,
) -> Result<Response> {
    let origin = format!("http://{HOST}");
    let mut headers = headers.to_vec();
    if !headers
        .iter()
        .any(|(name, _)| name.eq_ignore_ascii_case("origin"))
    {
        headers.push(("Origin", origin.as_str()));
    }
    let stream = connect(HOST, port, timeout)?;
    exchange(stream, HOST, method, path, &headers, None)
}
