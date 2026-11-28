//! 经公网入口证明访问控制真的生效：代理若吞掉或伪造 Authorization，这里的状态码就对不上。

use super::http::{self, Response};
use super::ws_client::WsClient;
use super::Options;
use anyhow::{ensure, Result};
use std::time::Duration;

const REPORT: &[u8] = br#"{"text":"protocol-smoke-denied"}"#;

const PROTECTED: [&str; 4] = [
    "/push/user%3A1001",
    "/broadcast/lobby",
    "/compute",
    "/jobs/user%3A1001",
];

pub fn check(options: &Options) -> Result<()> {
    for path in PROTECTED {
        let response = http::request(options, "POST", path, Some(REPORT))?;
        expect(&response, 401, path)?;
    }
    let user = options.signer.user(super::websocket::USER_SUBJECT)?;
    for path in PROTECTED {
        let response = http::bearer(options, &user, "POST", path, Some(REPORT))?;
        expect(&response, 403, path)?;
    }
    let anonymous = WsClient::rejected_status(
        &options.host,
        options.http_port,
        &options.http_host,
        "/ws",
        None,
        Duration::from_secs(3),
    )?;
    ensure!(
        anonymous == 401,
        "anonymous WebSocket upgrade returned {anonymous}"
    );
    Ok(())
}

fn expect(response: &Response, status: u16, path: &str) -> Result<()> {
    ensure!(
        response.status == status,
        "POST {path} returned {} instead of {status}: {}",
        response.status,
        String::from_utf8_lossy(&response.body)
    );
    Ok(())
}
