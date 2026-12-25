//! WebSocket 长连接负载：每个客户端一次只有一条消息在途，服务端处理 100ms 后回送。
//! 连接被关闭时，已发出而没收到回送的那条记为丢失，关闭码按 Close 帧记（没有 Close 帧记 `none`），随后换一个 ready 进程重连。

use super::pool::Pool;
use futures_util::{SinkExt, StreamExt};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::task::JoinHandle;
use tokio_tungstenite::tungstenite::Message;

const PACE: Duration = Duration::from_millis(20);
const ECHO_LIMIT: Duration = Duration::from_secs(5);

#[derive(Default)]
pub(super) struct WsCounts {
    pub sent: AtomicU64,
    pub echoed: AtomicU64,
    pub lost: AtomicU64,
    pub connects: AtomicU64,
    pub connect_failed: AtomicU64,
    pub closes: Mutex<BTreeMap<String, u64>>,
}

impl WsCounts {
    fn closed(&self, code: String) {
        *self.closes.lock().unwrap().entry(code).or_default() += 1;
    }

    pub fn line(&self) -> String {
        let closes = self
            .closes
            .lock()
            .unwrap()
            .iter()
            .map(|(code, count)| format!("{code}:{count}"))
            .collect::<Vec<_>>()
            .join(",");
        format!(
            "ws_sent={} ws_echoed={} ws_lost={} ws_connects={} ws_connect_failed={} ws_closes={{{closes}}}",
            self.sent.load(Ordering::Acquire),
            self.echoed.load(Ordering::Acquire),
            self.lost.load(Ordering::Acquire),
            self.connects.load(Ordering::Acquire),
            self.connect_failed.load(Ordering::Acquire),
        )
    }

    /// 停机连接一律以 1012 关闭；停读后客户端已发出的消息每条连接至多丢一条（发送节奏 20ms，远短于收尾窗口）。
    pub fn verdict(&self) -> Result<(), String> {
        let closes = self.closes.lock().unwrap();
        let restarts = closes.get("1012").copied().unwrap_or_default();
        let total: u64 = closes.values().sum();
        let lost = self.lost.load(Ordering::Acquire);
        if restarts != total || lost > total || self.connect_failed.load(Ordering::Acquire) > 0 {
            return Err(format!(
                "R14: WebSocket closes must all be 1012 with at most one lost message each: {}",
                self.line_of(&closes)
            ));
        }
        Ok(())
    }

    fn line_of(&self, closes: &BTreeMap<String, u64>) -> String {
        format!(
            "closes={closes:?} lost={} connect_failed={}",
            self.lost.load(Ordering::Acquire),
            self.connect_failed.load(Ordering::Acquire)
        )
    }
}

pub(super) fn spawn(
    pool: &Arc<Pool>,
    counts: &Arc<WsCounts>,
    clients: usize,
) -> Vec<JoinHandle<()>> {
    (0..clients)
        .map(|index| tokio::spawn(client(pool.clone(), counts.clone(), index)))
        .collect()
}

enum Ended {
    Stopped,
    Closed(String),
}

async fn client(pool: Arc<Pool>, counts: Arc<WsCounts>, index: usize) {
    let mut turn = index;
    while !pool.stop.load(Ordering::Acquire) {
        turn += 1;
        let Some(target) = pool.pick(turn) else {
            tokio::time::sleep(PACE).await;
            continue;
        };
        let Ok(Ok((socket, _))) = tokio::time::timeout(
            Duration::from_secs(1),
            tokio_tungstenite::connect_async(format!("ws://{target}/echo")),
        )
        .await
        else {
            counts.connect_failed.fetch_add(1, Ordering::AcqRel);
            tokio::time::sleep(PACE).await;
            continue;
        };
        counts.connects.fetch_add(1, Ordering::AcqRel);
        if let Ended::Closed(code) = converse(&pool, &counts, socket, index).await {
            counts.closed(code);
        }
    }
}

async fn converse(
    pool: &Pool,
    counts: &WsCounts,
    mut socket: tokio_tungstenite::WebSocketStream<
        tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
    >,
    index: usize,
) -> Ended {
    let mut sequence = 0u64;
    while !pool.stop.load(Ordering::Acquire) {
        sequence += 1;
        let text = format!("{index}-{sequence}");
        if socket
            .send(Message::Text(text.clone().into()))
            .await
            .is_err()
        {
            return Ended::Closed("send_failed".into());
        }
        counts.sent.fetch_add(1, Ordering::AcqRel);
        match tokio::time::timeout(ECHO_LIMIT, next_text(&mut socket)).await {
            Ok(Ok(echo)) if echo == text => {
                counts.echoed.fetch_add(1, Ordering::AcqRel);
            }
            Ok(Ok(_)) => {
                counts.lost.fetch_add(1, Ordering::AcqRel);
                return Ended::Closed("mismatch".into());
            }
            Ok(Err(code)) => {
                counts.lost.fetch_add(1, Ordering::AcqRel);
                return Ended::Closed(code);
            }
            Err(_) => {
                counts.lost.fetch_add(1, Ordering::AcqRel);
                return Ended::Closed("echo_timeout".into());
            }
        }
        tokio::time::sleep(PACE).await;
    }
    let _ = socket.close(None).await;
    Ended::Stopped
}

/// 下一条文本帧；连接结束时返回关闭码文本。
async fn next_text(
    socket: &mut tokio_tungstenite::WebSocketStream<
        tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
    >,
) -> Result<String, String> {
    loop {
        match socket.next().await {
            Some(Ok(Message::Text(text))) => return Ok(text.to_string()),
            Some(Ok(Message::Close(frame))) => {
                return Err(frame.map_or("none".into(), |frame| u16::from(frame.code).to_string()));
            }
            Some(Ok(_)) => {}
            Some(Err(_)) | None => return Err("none".into()),
        }
    }
}
