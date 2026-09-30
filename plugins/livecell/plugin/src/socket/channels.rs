//! 接入节点的 WS 回推通道登记表：owner 推送泵按通道号把整条消息投回浏览器连接。

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::{mpsc, Notify};

/// 回推通道的排队深度：socket 写停滞时拒收新消息而非无界堆积。
const CHANNEL_BUFFER: usize = 32;
/// 单条消息在组装完成前允许暂存的分块上限：owner 每条消息串行发帧，
/// 多留只会在丢帧时放大占用。
const MAX_PENDING_MESSAGES: usize = 4;

/// 一条完整消息的全部 WS 帧。整条投递或整条丢弃：只丢中间一帧会让浏览器
/// 留下永不完成的半份组装，且收不到任何 lagged 信号。
pub(crate) type MessageFrames = Vec<String>;

pub(crate) struct LivecellChannels {
    inner: Mutex<ChannelsInner>,
    max_channels: usize,
}

struct ChannelsInner {
    next: u64,
    map: HashMap<u64, ChannelSlot>,
}

struct ChannelSlot {
    sender: mpsc::Sender<MessageFrames>,
    lagged: Arc<AtomicBool>,
    vacated: Arc<Notify>,
    pending: HashMap<String, PendingMessage>,
}

struct PendingMessage {
    total: usize,
    parts: Vec<Option<String>>,
}

/// 回推通道的接收端：帧流本身有界，lagged 标志是丢弃整条消息后必须补给
/// 浏览器的信号，由会话循环在下一次写机会时发出。vacated 表示 owner 已摘除
/// 这条代理连接的 attachment，会话必须关闭让浏览器重连，否则推送静默中断。
pub(crate) struct ChannelReceiver {
    pub(crate) frames: mpsc::Receiver<MessageFrames>,
    pub(crate) vacated: Arc<Notify>,
    lagged: Arc<AtomicBool>,
}

impl ChannelReceiver {
    pub(crate) fn take_lagged(&self) -> bool {
        self.lagged.swap(false, Ordering::AcqRel)
    }
}

pub(crate) struct ChannelRegistration {
    channel: u64,
    channels: Arc<LivecellChannels>,
}

impl ChannelRegistration {
    pub(crate) fn channel(&self) -> u64 {
        self.channel
    }
}

impl Drop for ChannelRegistration {
    fn drop(&mut self) {
        self.channels
            .inner
            .lock()
            .expect("Livecell channels")
            .map
            .remove(&self.channel);
    }
}

#[derive(Debug)]
pub(crate) struct ChannelFull;

#[derive(serde::Deserialize)]
struct ChunkProbe {
    #[serde(rename = "$kxed")]
    marker: String,
    id: String,
    index: usize,
    total: usize,
}

impl LivecellChannels {
    pub(crate) fn new(max_channels: usize) -> Self {
        Self {
            inner: Mutex::new(ChannelsInner {
                next: 0,
                map: HashMap::new(),
            }),
            max_channels,
        }
    }

    pub(crate) fn register(
        self: &Arc<Self>,
    ) -> Result<(ChannelRegistration, ChannelReceiver), ChannelFull> {
        let mut guard = self.inner.lock().expect("Livecell channels");
        if guard.map.len() >= self.max_channels {
            return Err(ChannelFull);
        }
        let mut channel = guard.next.wrapping_add(1).max(1);
        while guard.map.contains_key(&channel) {
            channel = channel.wrapping_add(1).max(1);
        }
        let (tx, rx) = mpsc::channel(CHANNEL_BUFFER);
        let lagged = Arc::new(AtomicBool::new(false));
        let vacated = Arc::new(Notify::new());
        guard.map.insert(
            channel,
            ChannelSlot {
                sender: tx,
                lagged: lagged.clone(),
                vacated: vacated.clone(),
                pending: HashMap::new(),
            },
        );
        guard.next = channel;
        Ok((
            ChannelRegistration {
                channel,
                channels: self.clone(),
            },
            ChannelReceiver {
                frames: rx,
                vacated,
                lagged,
            },
        ))
    }

    /// owner 回告 attachment 已被摘除：notify_one 在会话尚未等待时也留下许可，信号不会丢。
    pub(crate) fn vacate(&self, channel: u64) {
        let guard = self.inner.lock().expect("Livecell channels");
        if let Some(slot) = guard.map.get(&channel) {
            slot.vacated.notify_one();
        }
    }

    /// owner 推送泵回推的帧先在这里重组成完整消息再投递。通道已注销或排队满时
    /// 丢弃整条消息并置 lagged 标志，语义与本地 broadcast lagging 一致。
    pub(crate) fn deliver(&self, channel: u64, frame: String) {
        // 整帧 JSON 探测放在锁外：这把锁串行全部通道的登记、注销与投递。
        let probe = chunk_probe(&frame);
        let mut guard = self.inner.lock().expect("Livecell channels");
        let Some(slot) = guard.map.get_mut(&channel) else {
            return;
        };
        let Some(message) = slot.accept(frame, probe) else {
            return;
        };
        if slot.sender.try_send(message).is_err() {
            slot.lagged.store(true, Ordering::Release);
        }
    }
}

impl ChannelSlot {
    fn accept(&mut self, frame: String, probe: Option<ChunkProbe>) -> Option<MessageFrames> {
        let Some(probe) = probe else {
            return Some(vec![frame]);
        };
        // total 直接决定一次 `vec![None; total]` 的分配量：owner 侧分帧受
        // MAX_BROWSER_RESPONSE_CHUNKS 约束，越过它的只可能是畸形或敌意投递。
        if probe.total > kxed_livecell::MAX_BROWSER_RESPONSE_CHUNKS {
            self.lagged.store(true, Ordering::Release);
            return None;
        }
        if self.pending.len() >= MAX_PENDING_MESSAGES && !self.pending.contains_key(&probe.id) {
            self.pending.clear();
            self.lagged.store(true, Ordering::Release);
        }
        let entry = self
            .pending
            .entry(probe.id.clone())
            .or_insert_with(|| PendingMessage {
                total: probe.total,
                parts: vec![None; probe.total],
            });
        if entry.total != probe.total || probe.index >= entry.total {
            self.pending.remove(&probe.id);
            self.lagged.store(true, Ordering::Release);
            return None;
        }
        entry.parts[probe.index] = Some(frame);
        if entry.parts.iter().any(Option::is_none) {
            return None;
        }
        let complete = self.pending.remove(&probe.id)?;
        Some(complete.parts.into_iter().flatten().collect())
    }
}

fn chunk_probe(frame: &str) -> Option<ChunkProbe> {
    let probe: ChunkProbe = serde_json::from_str(frame).ok()?;
    (probe.marker == "chunk" && probe.total > 0).then_some(probe)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chunk(id: &str, index: usize, total: usize) -> String {
        serde_json::json!({ "$kxed": "chunk", "id": id, "index": index, "total": total, "encoding": "base64", "data": "AA==" }).to_string()
    }

    #[tokio::test]
    async fn chunked_pushes_reach_the_socket_only_as_one_whole_message() {
        let channels = Arc::new(LivecellChannels::new(4));
        let (registration, mut receiver) = channels.register().unwrap();
        channels.deliver(registration.channel(), chunk("a", 1, 2));
        assert!(receiver.frames.try_recv().is_err());
        channels.deliver(registration.channel(), chunk("a", 0, 2));
        let delivered = receiver.frames.try_recv().expect("complete message");
        assert_eq!(delivered.len(), 2);
        assert!(!receiver.take_lagged());
    }

    #[tokio::test]
    async fn an_overflowing_push_is_dropped_whole_and_raises_the_lagged_flag() {
        let channels = Arc::new(LivecellChannels::new(4));
        let (registration, mut receiver) = channels.register().unwrap();
        for index in 0..CHANNEL_BUFFER {
            channels.deliver(registration.channel(), format!("{{\"n\":{index}}}"));
        }
        channels.deliver(registration.channel(), chunk("big", 0, 2));
        channels.deliver(registration.channel(), chunk("big", 1, 2));
        let mut received = Vec::new();
        while let Ok(message) = receiver.frames.try_recv() {
            received.push(message);
        }
        assert_eq!(received.len(), CHANNEL_BUFFER);
        assert!(received.iter().all(|message| message.len() == 1));
        assert!(receiver.take_lagged());
        assert!(!receiver.take_lagged());
    }
}
