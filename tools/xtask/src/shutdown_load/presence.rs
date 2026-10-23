use super::Fixture;
use crate::mixed_cluster::probes::deliver;
use crate::protocol::ws_client::WsClient;
use anyhow::{bail, ensure, Context, Result};
use std::time::{Duration, Instant};

/// 被替换进程退出后，presence 必须在这段时间内不再把它的 uid 路由给它；被测合同就是这个离线期限。
const OFFLINE_WINDOW: Duration = Duration::from_secs(10);

/// 在 `port` 上建一条绑定 `user:<subject>` 的 WebSocket，经 `via` push 到它直到收到，证明替换前 presence 路由可达。
/// 返回连接与 URL 路径段写法的 uid；连接随所在进程退出而断开，之后不再读写它。
pub fn bind(fixture: &Fixture, port: u16, via: u16, index: usize) -> Result<(WsClient, String)> {
    let subject = (3001 + index).to_string();
    let token = fixture.signer.user(&subject)?;
    let mut socket = WsClient::connect_with_bearer(
        "127.0.0.1",
        port,
        "127.0.0.1",
        "/ws",
        Some(&token),
        Duration::from_secs(3),
    )
    .with_context(|| format!("replica {index} WebSocket"))?;
    ensure!(
        socket.recv()?.bytes() == b"bound to uid and joined lobby",
        "replica {index} WebSocket bind"
    );
    let uid = format!("user%3A{subject}");
    let text = format!("before-replacement-{index}");
    deliver(&fixture.client, &mut socket, via, &uid, &text)
        .with_context(|| format!("push to replica {index} before its replacement"))?;
    Ok((socket, uid))
}

/// 停机前交给后台线程读到服务端 Close 为止，让 drain 的关闭握手得到应答；`join` 后连接已关闭。
pub fn await_close(mut socket: WsClient) -> std::thread::JoinHandle<Result<()>> {
    std::thread::spawn(move || {
        socket.set_read_timeout(super::EXIT_WINDOW)?;
        socket.await_server_close()
    })
}

/// 经 `via` push 到 `uid`，直到得到 404 `no_route` 的离线结局；期间只允许 503 与 504 `push_unconfirmed`，200 即失败。
pub fn offline(fixture: &Fixture, via: u16, uid: &str) -> Result<Duration> {
    let started = Instant::now();
    let path = format!("/push/{uid}");
    loop {
        let body = br#"{"text":"after-replacement"}"#;
        let response = fixture.client.request(via, "POST", &path, Some(body))?;
        let code = serde_json::from_slice::<serde_json::Value>(&response.body)
            .ok()
            .and_then(|value| value["error"].as_str().map(str::to_owned));
        match (response.status, code.as_deref()) {
            (404, Some("no_route")) => return Ok(started.elapsed()),
            (503, _) | (504, Some("push_unconfirmed")) => {}
            (status, _) => bail!(
                "push to {uid} via {via} after its process was replaced returned {status}: {}",
                String::from_utf8_lossy(&response.body)
            ),
        }
        ensure!(
            started.elapsed() < OFFLINE_WINDOW,
            "push to {uid} via {via} still had a route {OFFLINE_WINDOW:?} after its process exited"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}
