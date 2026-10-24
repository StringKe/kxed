//! 接入节点的 WS 回推通道登记表：owner 推送泵按通道号把整条消息投回浏览器连接。

#[cfg(test)]
mod tests;

use crate::metrics::{LivecellMetrics, PushDrop};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::{mpsc, Notify};

/// 回推通道的排队深度：socket 写停滞时拒收新消息而非无界堆积。
const CHANNEL_BUFFER: usize = 32;
/// 单条消息在组装完成前允许暂存的分块上限：owner 每条消息串行发帧，
/// 多留只会在丢帧时放大占用。
const MAX_PENDING_MESSAGES: usize = 4;
/// 单通道排队中与组装中消息的帧字节合计上限；空通道总接纳一条消息。
const MAX_CHANNEL_BYTES: usize = 2 * kxed_livecell::MAX_BROWSER_RESPONSE_BYTES;

/// 一条完整消息的全部 WS 帧。整条投递或整条丢弃：只丢中间一帧会让浏览器
/// 留下永不完成的半份组装，且收不到任何 lagged 信号。
pub(crate) type MessageFrames = Vec<String>;

/// 排队中的一条完整消息：被会话循环取出展开时，它的字节从通道预算里归还。
pub(crate) struct QueuedMessage {
    frames: MessageFrames,
    _charge: QueuedCharge,
}

struct QueuedCharge {
    queued: Arc<AtomicUsize>,
    bytes: usize,
}

impl Drop for QueuedCharge {
    fn drop(&mut self) {
        self.queued.fetch_sub(self.bytes, Ordering::AcqRel);
    }
}

impl QueuedMessage {
    fn new(frames: MessageFrames, queued: &Arc<AtomicUsize>) -> Self {
        let bytes = frames.iter().map(String::len).sum();
        queued.fetch_add(bytes, Ordering::AcqRel);
        Self {
            frames,
            _charge: QueuedCharge {
                queued: Arc::clone(queued),
                bytes,
            },
        }
    }
}

impl IntoIterator for QueuedMessage {
    type Item = String;
    type IntoIter = std::vec::IntoIter<String>;

    fn into_iter(self) -> Self::IntoIter {
        self.frames.into_iter()
    }
}

pub(crate) struct LivecellChannels {
    inner: Mutex<ChannelsInner>,
    max_channels: usize,
    metrics: Arc<LivecellMetrics>,
}

struct ChannelsInner {
    next: u64,
    map: HashMap<u64, ChannelSlot>,
}

struct ChannelSlot {
    sender: mpsc::Sender<QueuedMessage>,
    lagged: Arc<AtomicBool>,
    lagging: Arc<Notify>,
    vacated: Arc<Notify>,
    queued: Arc<AtomicUsize>,
    pending: HashMap<String, PendingMessage>,
    pending_bytes: usize,
    /// 本次投递期间整条丢弃的消息数，锁内累加、投递结束时计入指标。
    dropped: u64,
}

struct PendingMessage {
    total: usize,
    bytes: usize,
    parts: Vec<Option<String>>,
}

/// 回推通道的接收端：帧流本身有界，lagged 标志是丢弃整条消息后必须补给浏览器的信号，
/// 置位时同时唤醒 lagging，会话不等下一条消息就补发。vacated 表示 owner 已摘除
/// 这条代理连接的 attachment，会话必须告知浏览器重挂或重连，否则推送静默中断。
pub(crate) struct ChannelReceiver {
    pub(crate) frames: mpsc::Receiver<QueuedMessage>,
    pub(crate) vacated: Arc<Notify>,
    pub(crate) lagging: Arc<Notify>,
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
    pub(crate) fn new(max_channels: usize, metrics: Arc<LivecellMetrics>) -> Self {
        Self {
            inner: Mutex::new(ChannelsInner {
                next: 0,
                map: HashMap::new(),
            }),
            max_channels,
            metrics,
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
        let lagging = Arc::new(Notify::new());
        let vacated = Arc::new(Notify::new());
        guard.map.insert(
            channel,
            ChannelSlot {
                sender: tx,
                lagged: lagged.clone(),
                lagging: lagging.clone(),
                vacated: vacated.clone(),
                queued: Arc::default(),
                pending: HashMap::new(),
                pending_bytes: 0,
                dropped: 0,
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
                lagging,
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

    /// owner 推送泵回推的帧先在这里重组成完整消息再投递。通道已注销、排队满或超出字节上限时
    /// 丢弃整条消息并置 lagged 标志，语义与本地 broadcast lagging 一致。
    pub(crate) fn deliver(&self, channel: u64, frame: String) {
        // 整帧 JSON 探测放在锁外：这把锁串行全部通道的登记、注销与投递。
        let probe = chunk_probe(&frame);
        let mut guard = self.inner.lock().expect("Livecell channels");
        let Some(slot) = guard.map.get_mut(&channel) else {
            return;
        };
        if let Some(message) = slot.accept(frame, probe) {
            let message = QueuedMessage::new(message, &slot.queued);
            if slot.sender.try_send(message).is_err() {
                slot.drop_message();
            }
        }
        for _ in 0..std::mem::take(&mut slot.dropped) {
            self.metrics.record_push_drop(PushDrop::Channel);
        }
    }
}

impl ChannelSlot {
    fn drop_message(&mut self) {
        self.lagged.store(true, Ordering::Release);
        self.lagging.notify_one();
        self.dropped += 1;
    }

    fn accept(&mut self, frame: String, probe: Option<ChunkProbe>) -> Option<MessageFrames> {
        let Some(probe) = probe else {
            return self.admit(None, frame.len()).then(|| vec![frame]);
        };
        // total 直接决定一次 `vec![None; total]` 的分配量：owner 侧分帧受
        // MAX_BROWSER_RESPONSE_CHUNKS 约束，越过它的只可能是畸形或敌意投递。
        if probe.total > kxed_livecell::MAX_BROWSER_RESPONSE_CHUNKS {
            self.drop_message();
            return None;
        }
        if self.pending.len() >= MAX_PENDING_MESSAGES && !self.pending.contains_key(&probe.id) {
            self.pending.clear();
            self.pending_bytes = 0;
            self.drop_message();
        }
        if !self.admit(Some(&probe.id), frame.len()) {
            return None;
        }
        let entry = self
            .pending
            .entry(probe.id.clone())
            .or_insert_with(|| PendingMessage {
                total: probe.total,
                bytes: 0,
                parts: vec![None; probe.total],
            });
        if entry.total != probe.total || probe.index >= entry.total {
            self.discard_pending(&probe.id);
            self.drop_message();
            return None;
        }
        let added = frame.len();
        let replaced = entry.parts[probe.index]
            .replace(frame)
            .map_or(0, |old| old.len());
        entry.bytes = entry.bytes + added - replaced;
        self.pending_bytes = self.pending_bytes + added - replaced;
        if entry.parts.iter().any(Option::is_none) {
            return None;
        }
        let complete = self.pending.remove(&probe.id)?;
        self.pending_bytes -= complete.bytes;
        Some(complete.parts.into_iter().flatten().collect())
    }

    /// 本条消息以外的排队与组装字节为 0 时总接纳，否则越过 `MAX_CHANNEL_BYTES` 就整条丢弃。
    fn admit(&mut self, id: Option<&str>, frame_bytes: usize) -> bool {
        let own = id
            .and_then(|id| self.pending.get(id))
            .map_or(0, |message| message.bytes);
        let others = self.queued.load(Ordering::Acquire) + self.pending_bytes - own;
        if others == 0 || others + own + frame_bytes <= MAX_CHANNEL_BYTES {
            return true;
        }
        if let Some(id) = id {
            self.discard_pending(id);
        }
        self.drop_message();
        false
    }

    fn discard_pending(&mut self, id: &str) {
        if let Some(message) = self.pending.remove(id) {
            self.pending_bytes -= message.bytes;
        }
    }
}

fn chunk_probe(frame: &str) -> Option<ChunkProbe> {
    let probe: ChunkProbe = serde_json::from_str(frame).ok()?;
    (probe.marker == "chunk" && probe.total > 0).then_some(probe)
}
