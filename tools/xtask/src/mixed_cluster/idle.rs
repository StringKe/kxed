//! C6 冻结跨越 `server.websocket.read_idle_timeout`：冻结前在目标进程上建两条 WebSocket，冻结期间一条发一帧文本、
//! 一条不发。读泵恢复后先读 socket 再看期限，所以冻结期间收到的帧重新计时，那条连接继续收 push；
//! 没有入站帧的那条在恢复后按读空闲关闭，并计入该进程的 `reason="read_idle"`。

use super::probes::deliver;
use crate::protocol::ws_client::WsClient;
use crate::rooms_cluster::client::Client;
use crate::rooms_cluster::spawn::Node;
use crate::support::jwt::Signer;
use anyhow::{ensure, Context, Result};
use std::time::{Duration, Instant};

pub const READ_IDLE: Duration = Duration::from_secs(5);
pub const READ_IDLE_SETTING: &str = "5s";
/// 冻结至少比读空闲期限长 1s，恢复时期限确定已过。
pub const FREEZE_AT_LEAST: Duration = Duration::from_secs(6);
const READ_IDLE_METRIC: &str =
    "kxed_connection_read_timeout_total{protocol=\"websocket\",reason=\"read_idle\"}";

pub struct Sockets {
    port: u16,
    silent: WsClient,
    talking: WsClient,
    talking_uid: String,
    timeouts_before: u64,
}

/// 两条连接的 subject 按轮次取，不与负载 push 的探测 uid 重叠。
fn subject(round: usize, slot: usize) -> String {
    (30_000 + round * 2 + slot).to_string()
}

impl Sockets {
    /// 在冻结前调用；静默的那条从这里起不再读，下次读是恢复之后。
    pub fn open(client: &Client, signer: &Signer, node: &Node, round: usize) -> Result<Self> {
        let timeouts_before = read_idle_timeouts(client, node.http)?;
        let connect = |slot: usize| -> Result<WsClient> {
            let mut socket = WsClient::connect_with_bearer(
                "127.0.0.1",
                node.http,
                "127.0.0.1",
                "/ws",
                Some(&signer.user(&subject(round, slot))?),
                Duration::from_secs(3),
            )
            .with_context(|| format!("node {} WebSocket", node.index))?;
            ensure!(
                socket.recv()?.bytes() == b"bound to uid and joined lobby",
                "node {} WebSocket bind",
                node.index
            );
            Ok(socket)
        };
        Ok(Self {
            port: node.http,
            silent: connect(0)?,
            talking: connect(1)?,
            talking_uid: format!("user%3A{}", subject(round, 1)),
            timeouts_before,
        })
    }

    /// 进程已被 SIGSTOP：这一帧留在内核接收缓冲里，恢复后读泵先读到它。
    pub fn talk_while_frozen(&mut self) -> Result<()> {
        self.talking.send_text(r#"{"text":"sent while frozen"}"#)
    }

    /// SIGCONT 之后立即调用：静默连接在两个读空闲期限内被服务端结束，发过帧的连接经同一进程 push 仍能收到。
    pub fn after_resume(mut self, client: &Client, resumed: Instant) -> Result<()> {
        self.silent.set_read_timeout(2 * READ_IDLE)?;
        self.silent
            .await_end()
            .context("the silent WebSocket outlived a freeze longer than read_idle_timeout")?;
        let closed_after = resumed.elapsed();
        ensure!(
            closed_after <= 2 * READ_IDLE,
            "the silent WebSocket closed {closed_after:?} after SIGCONT"
        );
        deliver(
            client,
            &mut self.talking,
            self.port,
            &self.talking_uid,
            "after-freeze",
        )
        .context("the WebSocket that sent a frame during the freeze stopped receiving push")?;
        let _ = self.talking.close_normally();
        let timeouts = read_idle_timeouts(client, self.port)?;
        ensure!(
            timeouts > self.timeouts_before,
            "{READ_IDLE_METRIC} stayed at {timeouts} after the silent WebSocket closed"
        );
        println!(
            "C6 read_idle: silent closed {}ms after SIGCONT, talking kept push",
            closed_after.as_millis()
        );
        Ok(())
    }
}

fn read_idle_timeouts(client: &Client, port: u16) -> Result<u64> {
    let text = client.metrics(port)?;
    Ok(text
        .lines()
        .find_map(|line| line.strip_prefix(READ_IDLE_METRIC))
        .map_or(Ok(0.0), |value| value.trim().parse::<f64>())? as u64)
}
