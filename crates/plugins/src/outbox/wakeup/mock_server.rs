//! 单测专用内存 RESP Pub/Sub 桩服务端：支持多连接 `SUBSCRIBE` / `PUBLISH` / `PING` / `QUIT`，用于确定性验证跨进程唤醒。

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
use tokio::sync::broadcast;
use tokio::task::JoinHandle;

/// 运行在 `127.0.0.1:0` 的轻量 RESP Pub/Sub 桩服务端；析构时自动终止监听任务。
pub(crate) struct MockRedisPubsubServer {
    url: String,
    subscribers: Arc<Mutex<HashMap<String, usize>>>,
    subscribed_notify: Arc<tokio::sync::Notify>,
    task: JoinHandle<()>,
}

impl MockRedisPubsubServer {
    pub(crate) async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("redis://{}", listener.local_addr().unwrap());
        let (tx, _) = broadcast::channel::<(String, String)>(64);
        let subscribers: Arc<Mutex<HashMap<String, usize>>> = Arc::new(Mutex::new(HashMap::new()));
        let subscribed_notify = Arc::new(tokio::sync::Notify::new());
        let subs_for_accept = Arc::clone(&subscribers);
        let notify_for_accept = Arc::clone(&subscribed_notify);
        let task = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let tx = tx.clone();
                let subscribers = Arc::clone(&subs_for_accept);
                let notify = Arc::clone(&notify_for_accept);
                tokio::spawn(handle_connection(stream, tx, subscribers, notify));
            }
        });
        Self {
            url,
            subscribers,
            subscribed_notify,
            task,
        }
    }

    pub(crate) fn url(&self) -> &str {
        &self.url
    }

    /// 等待指定频道至少建立一个活跃订阅，消除测试中「发布早于订阅完成」的竞态。
    pub(crate) async fn wait_for_subscriber(&self, channel: &str) {
        loop {
            let notified = self.subscribed_notify.notified();
            if self
                .subscribers
                .lock()
                .unwrap()
                .get(channel)
                .copied()
                .unwrap_or(0)
                > 0
            {
                return;
            }
            notified.await;
        }
    }
}

impl Drop for MockRedisPubsubServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn handle_connection(
    stream: tokio::net::TcpStream,
    tx: broadcast::Sender<(String, String)>,
    subscribers: Arc<Mutex<HashMap<String, usize>>>,
    subscribed_notify: Arc<tokio::sync::Notify>,
) {
    let (read, mut write) = stream.into_split();
    let mut reader = BufReader::new(read);
    let mut rx = tx.subscribe();
    let mut channels: HashSet<String> = HashSet::new();

    loop {
        tokio::select! {
            cmd = read_resp_command(&mut reader) => {
                let Some(parts) = cmd else { break };
                let name = parts[0].to_ascii_uppercase();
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
                    "SUBSCRIBE" => {
                        for channel in &parts[1..] {
                            if channels.insert(channel.clone()) {
                                let mut guard = subscribers.lock().unwrap();
                                *guard.entry(channel.clone()).or_insert(0) += 1;
                                drop(guard);
                                subscribed_notify.notify_waiters();
                            }
                            let ack = format!(
                                "*3\r\n$9\r\nsubscribe\r\n${}\r\n{}\r\n:{}\r\n",
                                channel.len(),
                                channel,
                                channels.len()
                            );
                            if write.write_all(ack.as_bytes()).await.is_err() {
                                break;
                            }
                        }
                    }
                    "PUBLISH" if parts.len() >= 3 => {
                        let channel = parts[1].clone();
                        let payload = parts[2].clone();
                        let count = subscribers
                            .lock()
                            .unwrap()
                            .get(&channel)
                            .copied()
                            .unwrap_or(0);
                        let _ = tx.send((channel, payload));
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
            msg = rx.recv(), if !channels.is_empty() => {
                let Ok((channel, payload)) = msg else { continue };
                if !channels.contains(&channel) {
                    continue;
                }
                let frame = format!(
                    "*3\r\n$7\r\nmessage\r\n${}\r\n{}\r\n${}\r\n{}\r\n",
                    channel.len(),
                    channel,
                    payload.len(),
                    payload
                );
                if write.write_all(frame.as_bytes()).await.is_err() {
                    break;
                }
            }
        }
    }

    if !channels.is_empty() {
        let mut guard = subscribers.lock().unwrap();
        for channel in channels {
            if let Some(count) = guard.get_mut(&channel) {
                *count = count.saturating_sub(1);
            }
        }
    }
}

async fn read_resp_command(
    reader: &mut BufReader<tokio::net::tcp::OwnedReadHalf>,
) -> Option<Vec<String>> {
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
        let mut buf = vec![0u8; len + 2];
        reader.read_exact(&mut buf).await.ok()?;
        buf.truncate(len);
        parts.push(String::from_utf8(buf).ok()?);
    }
    Some(parts)
}
