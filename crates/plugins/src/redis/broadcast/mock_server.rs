//! 单测专用二进制安全内存 RESP Pub/Sub 桩服务端：支持多连接 `SUBSCRIBE`/`SSUBSCRIBE`/`PUBLISH`/`SPUBLISH`，
//! 并提供主动踢断订阅连接的能力以确定性验证断线重连与 `BroadcastEvent::Reconnected`。

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
use tokio::sync::broadcast;
use tokio::task::JoinHandle;

#[derive(Clone)]
struct PublishedFrame {
    channel: String,
    payload: Vec<u8>,
    sharded: bool,
}

#[derive(Default)]
struct ServerState {
    active_subscribers: HashMap<String, usize>,
    total_subscribes: HashMap<String, usize>,
}

/// 运行在 `127.0.0.1:0` 的二进制安全 RESP Pub/Sub 桩服务端；析构时自动停止监听。
pub(super) struct MockRedisPubsubServer {
    url: String,
    state: Arc<Mutex<ServerState>>,
    state_notify: Arc<tokio::sync::Notify>,
    disconnect_tx: broadcast::Sender<()>,
    task: JoinHandle<()>,
}

impl MockRedisPubsubServer {
    pub(super) async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("redis://{}", listener.local_addr().unwrap());
        let (pub_tx, _) = broadcast::channel::<PublishedFrame>(128);
        let (disconnect_tx, _) = broadcast::channel::<()>(16);
        let state = Arc::new(Mutex::new(ServerState::default()));
        let state_notify = Arc::new(tokio::sync::Notify::new());
        let state_for_accept = Arc::clone(&state);
        let notify_for_accept = Arc::clone(&state_notify);
        let disconnect_for_accept = disconnect_tx.clone();
        let task = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let pub_tx = pub_tx.clone();
                let disconnect_rx = disconnect_for_accept.subscribe();
                let state = Arc::clone(&state_for_accept);
                let notify = Arc::clone(&notify_for_accept);
                tokio::spawn(handle_connection(
                    stream,
                    pub_tx,
                    disconnect_rx,
                    state,
                    notify,
                ));
            }
        });
        Self {
            url,
            state,
            state_notify,
            disconnect_tx,
            task,
        }
    }

    pub(super) fn url(&self) -> &str {
        &self.url
    }

    /// 等待指定频道至少达到 `min_count` 个活跃订阅连接。
    pub(super) async fn wait_for_subscribers(&self, channel: &str, min_count: usize) {
        loop {
            let notified = self.state_notify.notified();
            let current = self
                .state
                .lock()
                .unwrap()
                .active_subscribers
                .get(channel)
                .copied()
                .unwrap_or(0);
            if current >= min_count {
                return;
            }
            notified.await;
        }
    }

    /// 主动断开当前所有处于订阅态的 TCP 连接，模拟 Redis 闪断或节点切换。
    pub(super) fn disconnect_all_subscribers(&self) {
        let _ = self.disconnect_tx.send(());
    }
}

impl Drop for MockRedisPubsubServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn handle_connection(
    stream: tokio::net::TcpStream,
    pub_tx: broadcast::Sender<PublishedFrame>,
    mut disconnect_rx: broadcast::Receiver<()>,
    state: Arc<Mutex<ServerState>>,
    state_notify: Arc<tokio::sync::Notify>,
) {
    let (read, mut write) = stream.into_split();
    let mut reader = BufReader::new(read);
    let mut pub_rx = pub_tx.subscribe();
    let mut channels: HashSet<String> = HashSet::new();

    loop {
        tokio::select! {
            biased;
            signal = disconnect_rx.recv(), if !channels.is_empty() => {
                if signal.is_ok() {
                    let _ = write.shutdown().await;
                    break;
                }
            }
            cmd = read_resp_command(&mut reader) => {
                let Some(parts) = cmd else { break };
                let Some(name_bytes) = parts.first() else { break };
                let name = String::from_utf8_lossy(name_bytes).to_ascii_uppercase();
                match name.as_str() {
                    "PING" => {
                        if write.write_all(b"+PONG\r\n").await.is_err() {
                            break;
                        }
                    }
                    "QUIT" => {
                        let _ = write.write_all(b"+OK\r\n").await;
                        break;
                    }
                    "SUBSCRIBE" | "SSUBSCRIBE" => {
                        let ack_kind = if name == "SSUBSCRIBE" { "ssubscribe" } else { "subscribe" };
                        for raw_channel in &parts[1..] {
                            let channel = String::from_utf8_lossy(raw_channel).into_owned();
                            if channels.insert(channel.clone()) {
                                let mut guard = state.lock().unwrap();
                                *guard.active_subscribers.entry(channel.clone()).or_insert(0) += 1;
                                *guard.total_subscribes.entry(channel.clone()).or_insert(0) += 1;
                                drop(guard);
                                state_notify.notify_waiters();
                            }
                            if write_subscribe_ack(&mut write, ack_kind, &channel, channels.len()).await.is_err() {
                                break;
                            }
                        }
                    }
                    "UNSUBSCRIBE" | "SUNSUBSCRIBE" => {
                        let ack_kind = if name == "SUNSUBSCRIBE" { "sunsubscribe" } else { "unsubscribe" };
                        for raw_channel in &parts[1..] {
                            let channel = String::from_utf8_lossy(raw_channel).into_owned();
                            if channels.remove(&channel) {
                                let mut guard = state.lock().unwrap();
                                if let Some(count) = guard.active_subscribers.get_mut(&channel) {
                                    *count = count.saturating_sub(1);
                                }
                                drop(guard);
                                state_notify.notify_waiters();
                            }
                            if write_subscribe_ack(&mut write, ack_kind, &channel, channels.len()).await.is_err() {
                                break;
                            }
                        }
                    }
                    "PUBLISH" | "SPUBLISH" if parts.len() >= 3 => {
                        let channel = String::from_utf8_lossy(&parts[1]).into_owned();
                        let payload = parts[2].clone();
                        let count = state
                            .lock()
                            .unwrap()
                            .active_subscribers
                            .get(&channel)
                            .copied()
                            .unwrap_or(0);
                        let _ = pub_tx.send(PublishedFrame {
                            channel,
                            payload,
                            sharded: name == "SPUBLISH",
                        });
                        let reply = format!(":{count}\r\n");
                        if write.write_all(reply.as_bytes()).await.is_err() {
                            break;
                        }
                    }
                    _ => {
                        if write.write_all(b"+OK\r\n").await.is_err() {
                            break;
                        }
                    }
                }
            }
            msg = pub_rx.recv(), if !channels.is_empty() => {
                let Ok(frame) = msg else { continue };
                if !channels.contains(&frame.channel) {
                    continue;
                }
                let kind = if frame.sharded { "smessage" } else { "message" };
                if write_pubsub_message(&mut write, kind, &frame.channel, &frame.payload).await.is_err() {
                    break;
                }
            }
        }
    }

    if !channels.is_empty() {
        let mut guard = state.lock().unwrap();
        for channel in channels {
            if let Some(count) = guard.active_subscribers.get_mut(&channel) {
                *count = count.saturating_sub(1);
            }
        }
        drop(guard);
        state_notify.notify_waiters();
    }
}

async fn write_subscribe_ack(
    write: &mut tokio::net::tcp::OwnedWriteHalf,
    kind: &str,
    channel: &str,
    total: usize,
) -> std::io::Result<()> {
    let ack = format!(
        "*3\r\n${}\r\n{}\r\n${}\r\n{}\r\n:{}\r\n",
        kind.len(),
        kind,
        channel.len(),
        channel,
        total
    );
    write.write_all(ack.as_bytes()).await
}

async fn write_pubsub_message(
    write: &mut tokio::net::tcp::OwnedWriteHalf,
    kind: &str,
    channel: &str,
    payload: &[u8],
) -> std::io::Result<()> {
    let header = format!(
        "*3\r\n${}\r\n{}\r\n${}\r\n{}\r\n${}\r\n",
        kind.len(),
        kind,
        channel.len(),
        channel,
        payload.len()
    );
    write.write_all(header.as_bytes()).await?;
    write.write_all(payload).await?;
    write.write_all(b"\r\n").await
}

async fn read_resp_command(
    reader: &mut BufReader<tokio::net::tcp::OwnedReadHalf>,
) -> Option<Vec<Vec<u8>>> {
    let mut line = String::new();
    if reader.read_line(&mut line).await.ok()? == 0 {
        return None;
    }
    let count: usize = line.trim_end().strip_prefix('*')?.parse().ok()?;
    let mut parts = Vec::with_capacity(count);
    for _ in 0..count {
        line.clear();
        if reader.read_line(&mut line).await.ok()? == 0 {
            return None;
        }
        let len: usize = line.trim_end().strip_prefix('$')?.parse().ok()?;
        let mut buf = vec![0_u8; len + 2];
        reader.read_exact(&mut buf).await.ok()?;
        buf.truncate(len);
        parts.push(buf);
    }
    Some(parts)
}
