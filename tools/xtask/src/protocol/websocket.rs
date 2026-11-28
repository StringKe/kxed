use super::http;
use super::ws_client::WsClient;
use super::{retry, Options};
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use std::time::Duration;

/// full-backend 用 bigint actor id，因此 JWT subject 取十进制数字。
pub const USER_SUBJECT: &str = "1001";
/// 连接 uid 是 `<guard>:<subject>`，用户 JWT 落在缺省 guard `user`；这里是 URL 路径段写法。
const USER_UID_SEGMENT: &str = "user%3A1001";

pub fn check(options: &Options) -> Result<()> {
    let token = options.signer.user(USER_SUBJECT)?;
    let mut client = WsClient::connect_with_bearer(
        &options.host,
        options.http_port,
        &options.http_host,
        "/ws",
        Some(&token),
        Duration::from_secs(3),
    )?;
    let login = client.recv().context("WebSocket bind response")?;
    ensure!(
        login.is_binary(),
        "bind response was not a binary WebSocket frame"
    );
    ensure!(
        login.bytes() == b"bound to uid and joined lobby",
        "unexpected WebSocket bind response"
    );
    client.set_read_timeout(Duration::from_secs(10))?;
    dispatch_task(options)?;
    check_event(
        client.recv().context("immediate Task result push")?.bytes(),
        "report.ready",
        "protocol-smoke-report",
    )?;
    dispatch_delayed_job(options)?;
    check_event(
        client.recv().context("delayed Task result push")?.bytes(),
        "report.ready",
        "protocol-smoke-delayed-report",
    )?;
    client.send_text(&serde_json::to_string(
        &json!({"text": "websocket-smoke-message"}),
    )?)?;
    check_event(
        client.recv().context("Event broadcast")?.bytes(),
        "chat.posted",
        "websocket-smoke-message",
    )?;
    client.close_normally()
}

fn dispatch_task(options: &Options) -> Result<()> {
    retry("Task dispatch", Duration::from_secs(30), || {
        let response = http::ok(
            options,
            "POST",
            &format!("/jobs/{USER_UID_SEGMENT}"),
            Some(br#"{"text":"protocol-smoke-report"}"#),
        )?;
        ensure!(response == b"queued\n", "unexpected Task response");
        Ok(())
    })
}

fn dispatch_delayed_job(options: &Options) -> Result<()> {
    retry("delayed Task dispatch", Duration::from_secs(30), || {
        let response = http::ok(
            options,
            "POST",
            &format!("/jobs/{USER_UID_SEGMENT}?delay_ms=50"),
            Some(br#"{"text":"protocol-smoke-delayed-report"}"#),
        )?;
        ensure!(response == b"queued\n", "unexpected delayed Task response");
        Ok(())
    })
}

fn check_event(payload: &[u8], message_type: &str, text: &str) -> Result<()> {
    let event: Value = serde_json::from_slice(payload).context("invalid event JSON")?;
    ensure!(
        event["body"]["message_type"] == message_type,
        "unexpected event message_type"
    );
    ensure!(event["body"]["text"] == text, "unexpected event text");
    Ok(())
}
