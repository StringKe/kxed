use super::{connect, exchange, Response};
use anyhow::Result;
use std::time::Duration;

/// 故障注入期间 handler 可以合法地等到 request timeout 才应答，读写期限由调用方按被测上限给出。
pub(crate) fn request_within(
    port: u16,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    timeout: Duration,
) -> Result<Response> {
    let stream = connect("127.0.0.1", port, timeout)?;
    exchange(stream, "127.0.0.1", method, path, headers, None)
}
