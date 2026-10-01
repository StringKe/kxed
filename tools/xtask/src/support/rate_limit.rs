//! full-backend 的 SecurityPlugin 限流是每进程 100 次每秒、突发 200，场景 harness 的连读与重提会撞上它。
//! 429 由限流层在 handler 之前给出，没有副作用，按 Retry-After 有界重试，不能当成被测行为的结果。

use crate::protocol::http::Response;
use anyhow::Result;
use std::time::Duration;

const ATTEMPTS: usize = 50;
const PAUSE: Duration = Duration::from_millis(100);

pub fn retry_rate_limited(mut send: impl FnMut() -> Result<Response>) -> Result<Response> {
    let mut attempts = 1;
    loop {
        let response = send()?;
        if response.status != 429 || attempts >= ATTEMPTS {
            return Ok(response);
        }
        attempts += 1;
        let wait = response
            .headers
            .get("retry-after")
            .and_then(|value| value.parse::<u64>().ok())
            .map_or(Duration::ZERO, Duration::from_secs);
        std::thread::sleep(wait.max(PAUSE));
    }
}
