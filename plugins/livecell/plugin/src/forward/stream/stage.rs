//! owner 侧大响应暂存表：60 KiB 以上的回复由接入节点按滑动窗口拉取。

use crate::forward::wire::{ForwardWireError, LcReply};
use bytes::Bytes;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub(crate) const STREAM_TTL: Duration = Duration::from_secs(10);

/// owner 侧大响应暂存表。预算耗尽时拒绝新建 stream，绝不淘汰已被拉取过
/// 块的条目；条目在全部块取走或 TTL 到期后释放。
pub(crate) struct StreamStage {
    inner: Mutex<StageInner>,
    budget_bytes: usize,
    ttl: Duration,
    active: AtomicU64,
    bytes_total: AtomicU64,
    rejected_total: AtomicU64,
}

struct StageInner {
    next_stream: u64,
    total_bytes: usize,
    entries: HashMap<u64, StagedReply>,
}

pub(crate) struct StagedReply {
    chunks: Vec<Bytes>,
    created_at: Instant,
    fetched_chunks: u32,
}

impl StreamStage {
    pub(crate) fn new(budget_bytes: usize, ttl: Duration) -> Self {
        Self {
            inner: Mutex::new(StageInner {
                next_stream: 0,
                total_bytes: 0,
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
        let chunks = chunk_reply(reply);
        let total: usize = chunks.iter().map(Bytes::len).sum();
        let mut guard = self.inner.lock().expect("Livecell stream stage");
        let StageInner {
            next_stream,
            total_bytes,
            entries,
        } = &mut *guard;
        let now = Instant::now();
        entries.retain(|_, entry| {
            let alive = now.duration_since(entry.created_at) < self.ttl;
            if !alive {
                *total_bytes = total_bytes.saturating_sub(entry.total_len());
            }
            alive
        });
        if *total_bytes + total > self.budget_bytes {
            drop(guard);
            self.rejected_total.fetch_add(1, Ordering::Relaxed);
            return Err(StageRejected::BudgetExhausted);
        }
        *next_stream = next_stream.wrapping_add(1);
        let stream = *next_stream;
        let count = chunks.len() as u32;
        let bytes = total as u32;
        *total_bytes += total;
        entries.insert(
            stream,
            StagedReply {
                chunks,
                created_at: now,
                fetched_chunks: 0,
            },
        );
        self.active.store(entries.len() as u64, Ordering::Relaxed);
        self.bytes_total.fetch_add(total as u64, Ordering::Relaxed);
        Ok((stream, count, bytes))
    }

    pub(crate) fn fetch(&self, stream: u64, index: u32) -> Option<Bytes> {
        let mut guard = self.inner.lock().expect("Livecell stream stage");
        let StageInner {
            total_bytes,
            entries,
            ..
        } = &mut *guard;
        let now = Instant::now();
        entries.retain(|_, entry| {
            let alive = now.duration_since(entry.created_at) < self.ttl;
            if !alive {
                *total_bytes = total_bytes.saturating_sub(entry.total_len());
            }
            alive
        });
        let entry = entries.get_mut(&stream)?;
        let chunk = entry.chunks.get(index as usize)?.clone();
        entry.fetched_chunks = entry.fetched_chunks.saturating_add(1);
        if entry.fetched_chunks as usize >= entry.chunks.len() {
            let entry = entries.remove(&stream).expect("entry just fetched");
            *total_bytes = total_bytes.saturating_sub(entry.total_len());
        }
        self.active.store(entries.len() as u64, Ordering::Relaxed);
        Some(chunk)
    }

    #[cfg(test)]
    pub(crate) fn staged_entries(&self) -> u64 {
        self.active.load(Ordering::Relaxed)
    }

    pub(crate) fn render(&self) -> String {
        use std::fmt::Write as _;
        let mut out = String::new();
        let _ = writeln!(out, "# TYPE kxed_livecell_stream_active gauge");
        let _ = writeln!(
            out,
            "kxed_livecell_stream_active {}",
            self.active.load(Ordering::Relaxed)
        );
        let _ = writeln!(out, "# TYPE kxed_livecell_stream_bytes_total counter");
        let _ = writeln!(
            out,
            "kxed_livecell_stream_bytes_total {}",
            self.bytes_total.load(Ordering::Relaxed)
        );
        let _ = writeln!(out, "# TYPE kxed_livecell_stream_rejected_total counter");
        let _ = writeln!(
            out,
            "kxed_livecell_stream_rejected_total {}",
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
    while rest.len() > crate::forward::wire::LC_CHUNK_BYTES {
        chunks.push(rest.split_to(crate::forward::wire::LC_CHUNK_BYTES));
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
    if body.len() <= crate::forward::wire::LC_INLINE_BYTES {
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
mod tests {
    use super::*;
    use crate::forward::wire::LC_INLINE_BYTES;

    #[test]
    fn small_replies_stay_inline_and_large_replies_stage() {
        let stage = StreamStage::new(1024 * 1024, Duration::from_secs(10));
        let (reply, body) =
            inline_or_stream(200, None, Bytes::from_static(b"tiny"), &stage).unwrap();
        assert!(matches!(
            reply,
            LcReply::Inline {
                http_status: 200,
                session: None
            }
        ));
        assert_eq!(body.len(), 4);

        let large = vec![b'y'; LC_INLINE_BYTES + 1];
        let (reply, body) = inline_or_stream(200, None, Bytes::from(large), &stage).unwrap();
        let LcReply::Stream { chunks, bytes, .. } = reply else {
            panic!("large reply must stage");
        };
        assert_eq!(chunks, 2);
        assert_eq!(bytes as usize, LC_INLINE_BYTES + 1);
        assert!(body.is_empty());
    }

    #[test]
    fn budget_exhaustion_rejects_new_streams_without_evicting_active_ones() {
        let stage = StreamStage::new(4 * 1024, Duration::from_secs(10));
        let (stream, _, _) = stage.stage(payload(3 * 1024)).expect("first stream stages");
        assert_eq!(
            stage.stage(payload(3 * 1024)).unwrap_err(),
            StageRejected::BudgetExhausted
        );
        assert!(
            stage.fetch(stream, 0).is_some(),
            "budget 压力绝不淘汰已在拉取的条目"
        );
    }

    #[test]
    fn staged_entries_release_after_the_last_chunk_is_fetched() {
        let stage = StreamStage::new(1024 * 1024, Duration::from_secs(10));
        let (stream, chunks, _) = stage.stage(payload(LC_INLINE_BYTES + 1)).unwrap();
        assert_eq!(chunks, 2);
        assert!(stage.fetch(stream, 0).is_some());
        assert_eq!(stage.staged_entries(), 1);
        assert!(stage.fetch(stream, 1).is_some());
        assert_eq!(stage.staged_entries(), 0);
        assert!(stage.fetch(stream, 0).is_none());
    }

    fn payload(len: usize) -> Bytes {
        Bytes::from(vec![b'x'; len])
    }
}
