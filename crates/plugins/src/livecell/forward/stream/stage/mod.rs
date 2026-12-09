//! owner 侧大响应暂存表：60 KiB 以上的回复由接入节点按滑动窗口拉取。

use crate::livecell::forward::wire::{ForwardWireError, LcReply};
use bytes::Bytes;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// owner 侧大响应暂存表：预算耗尽时拒绝新建 stream，不淘汰已被拉取过块的条目；条目在全部读者取走全部块或 TTL 到期后释放。
/// 请求回复与 relay 扇出各占一份 `budget_bytes`，扇出积压不影响首屏与命令回复。
pub(crate) struct StreamStage {
    inner: Mutex<StageInner>,
    budget_bytes: usize,
    ttl: Duration,
    active: AtomicU64,
    bytes_total: AtomicU64,
    rejected_total: AtomicU64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Pool {
    Reply,
    Relay,
}

struct StageInner {
    next_stream: u64,
    reply_bytes: usize,
    relay_bytes: usize,
    entries: HashMap<u64, StagedReply>,
}

pub(crate) struct StagedReply {
    chunks: Vec<Bytes>,
    created_at: Instant,
    pool: Pool,
    pending_fetches: usize,
}

impl StageInner {
    fn pool_bytes(&mut self, pool: Pool) -> &mut usize {
        match pool {
            Pool::Reply => &mut self.reply_bytes,
            Pool::Relay => &mut self.relay_bytes,
        }
    }

    fn release(&mut self, stream: u64) {
        if let Some(entry) = self.entries.remove(&stream) {
            let used = self.pool_bytes(entry.pool);
            *used = used.saturating_sub(entry.total_len());
        }
    }

    fn expire(&mut self, now: Instant, ttl: Duration) {
        let expired: Vec<u64> = self
            .entries
            .iter()
            .filter(|(_, entry)| now.duration_since(entry.created_at) >= ttl)
            .map(|(stream, _)| *stream)
            .collect();
        for stream in expired {
            self.release(stream);
        }
    }
}

impl StreamStage {
    pub(crate) fn new(budget_bytes: usize, ttl: Duration) -> Self {
        Self {
            inner: Mutex::new(StageInner {
                next_stream: 0,
                reply_bytes: 0,
                relay_bytes: 0,
                entries: HashMap::new(),
            }),
            budget_bytes,
            ttl,
            active: AtomicU64::new(0),
            bytes_total: AtomicU64::new(0),
            rejected_total: AtomicU64::new(0),
        }
    }

    pub(crate) fn stage(&self, reply: Bytes) -> Result<(u64, u32, u32), StageRejected> {
        self.stage_in(Pool::Reply, reply, 1)
    }

    /// 一条扇出载荷对所有 peer 共用同一份字节与同一个 stream：预算只计一次，条目在 `readers` 个 peer 都取完全部块后释放。
    pub(crate) fn stage_relay(
        &self,
        payload: Bytes,
        readers: usize,
    ) -> Result<(u64, u32, u32), StageRejected> {
        self.stage_in(Pool::Relay, payload, readers.max(1))
    }

    /// tell 未送达的 peer 永远不会来拉取，提前退出读者名单以免条目占满 TTL。
    pub(crate) fn forfeit(&self, stream: u64) {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let Some(entry) = guard.entries.get_mut(&stream) else {
            return;
        };
        entry.pending_fetches = entry.pending_fetches.saturating_sub(entry.chunks.len());
        if entry.pending_fetches == 0 {
            guard.release(stream);
        }
        self.active
            .store(guard.entries.len() as u64, Ordering::Relaxed);
    }

    fn stage_in(
        &self,
        pool: Pool,
        payload: Bytes,
        readers: usize,
    ) -> Result<(u64, u32, u32), StageRejected> {
        let chunks = chunk_reply(payload);
        let total: usize = chunks.iter().map(Bytes::len).sum();
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.expire(Instant::now(), self.ttl);
        if *guard.pool_bytes(pool) + total > self.budget_bytes {
            drop(guard);
            self.rejected_total.fetch_add(1, Ordering::Relaxed);
            return Err(StageRejected::BudgetExhausted);
        }
        guard.next_stream = guard.next_stream.wrapping_add(1);
        let stream = guard.next_stream;
        let count = chunks.len() as u32;
        *guard.pool_bytes(pool) += total;
        let pending_fetches = chunks.len().saturating_mul(readers);
        guard.entries.insert(
            stream,
            StagedReply {
                chunks,
                created_at: Instant::now(),
                pool,
                pending_fetches,
            },
        );
        self.active
            .store(guard.entries.len() as u64, Ordering::Relaxed);
        self.bytes_total.fetch_add(total as u64, Ordering::Relaxed);
        Ok((stream, count, total as u32))
    }

    pub(crate) fn fetch(&self, stream: u64, index: u32) -> Option<Bytes> {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.expire(Instant::now(), self.ttl);
        let entry = guard.entries.get_mut(&stream)?;
        let chunk = entry.chunks.get(index as usize)?.clone();
        entry.pending_fetches = entry.pending_fetches.saturating_sub(1);
        if entry.pending_fetches == 0 {
            guard.release(stream);
        }
        self.active
            .store(guard.entries.len() as u64, Ordering::Relaxed);
        Some(chunk)
    }

    #[cfg(test)]
    pub(crate) fn staged_entries(&self) -> u64 {
        self.active.load(Ordering::Relaxed)
    }

    pub(crate) fn render(&self) -> String {
        use crate::livecell::metrics::header;
        use std::fmt::Write as _;
        let mut out = String::new();
        header(
            &mut out,
            "kxed_livecell_streams",
            "Staged Livecell reply streams waiting to be fetched.",
            "gauge",
        );
        let _ = writeln!(
            out,
            "kxed_livecell_streams {}",
            self.active.load(Ordering::Relaxed)
        );
        header(
            &mut out,
            "kxed_livecell_stream_bytes_total",
            "Bytes staged for chunked Livecell replies.",
            "counter",
        );
        let _ = writeln!(
            out,
            "kxed_livecell_stream_bytes_total {}",
            self.bytes_total.load(Ordering::Relaxed)
        );
        header(
            &mut out,
            "kxed_livecell_stream_reject_total",
            "Livecell replies rejected because the stream budget was exhausted.",
            "counter",
        );
        let _ = writeln!(
            out,
            "kxed_livecell_stream_reject_total {}",
            self.rejected_total.load(Ordering::Relaxed)
        );
        out
    }
}

impl StagedReply {
    fn total_len(&self) -> usize {
        self.chunks.iter().map(Bytes::len).sum()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StageRejected {
    BudgetExhausted,
}

fn chunk_reply(reply: Bytes) -> Vec<Bytes> {
    let mut chunks = Vec::new();
    let mut rest = reply;
    while rest.len() > crate::livecell::forward::wire::LC_CHUNK_BYTES {
        chunks.push(rest.split_to(crate::livecell::forward::wire::LC_CHUNK_BYTES));
    }
    if !rest.is_empty() {
        chunks.push(rest);
    }
    chunks
}

pub(crate) fn inline_or_stream(
    http_status: u16,
    session: Option<String>,
    body: Bytes,
    stage: &StreamStage,
) -> Result<(LcReply, Bytes), ForwardWireError> {
    if body.len() <= crate::livecell::forward::wire::LC_INLINE_BYTES {
        return Ok((
            LcReply::Inline {
                http_status,
                session,
            },
            body,
        ));
    }
    let (stream, chunks, bytes) = stage
        .stage(body)
        .map_err(|_| ForwardWireError::ReplyTooLarge)?;
    Ok((
        LcReply::Stream {
            http_status,
            session,
            stream,
            chunks,
            bytes,
        },
        Bytes::new(),
    ))
}

#[cfg(test)]
mod tests;
