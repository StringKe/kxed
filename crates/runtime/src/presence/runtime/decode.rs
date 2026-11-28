use crate::fabric::Uid;
use crate::presence::tracking::TopicFrame;
use crate::presence::types::{Evict, Put, SyncFrame, MAX_UID_BYTES};
use bytes::Bytes;
use serde::Deserialize;

#[derive(Deserialize)]
struct BorrowedUid<'a>(#[serde(borrow)] &'a [u8]);

#[derive(Deserialize)]
struct BorrowedPut<'a> {
    #[serde(borrow)]
    uid: BorrowedUid<'a>,
    node: u128,
    generation: u64,
    seq: u64,
}

#[derive(Deserialize)]
struct BorrowedEvict<'a> {
    #[serde(borrow)]
    uid: BorrowedUid<'a>,
    node: u128,
    generation: u64,
    seq: u64,
}

#[derive(Deserialize)]
enum BorrowedSyncFrame<'a> {
    Begin {
        node: u128,
        generation: u64,
        revision: u64,
        count: u64,
    },
    Entry {
        node: u128,
        generation: u64,
        revision: u64,
        #[serde(borrow)]
        uid: BorrowedUid<'a>,
        seq: u64,
    },
    End {
        node: u128,
        generation: u64,
        revision: u64,
        count: u64,
    },
    Empty {
        node: u128,
        generation: u64,
        revision: u64,
    },
    Disconnect {
        node: u128,
        generation: u64,
        seq: u64,
        #[serde(borrow)]
        uid: BorrowedUid<'a>,
        code: u16,
    },
    Topic(TopicFrame),
}

/// 对端帧整段必须恰好是一个值，尾随字节说明发送方与本机的帧格式不一致。
fn exact<'a, T: Deserialize<'a>>(payload: &'a [u8]) -> Option<T> {
    let (value, rest) = postcard::take_from_bytes::<T>(payload).ok()?;
    rest.is_empty().then_some(value)
}

pub(crate) fn decode_put(payload: &Bytes) -> Option<Put> {
    let put = exact::<BorrowedPut<'_>>(payload)?;
    Some(Put {
        uid: shared_uid(payload, put.uid.0)?,
        node: put.node,
        generation: put.generation,
        seq: put.seq,
    })
}

pub(crate) fn decode_evict(payload: &Bytes) -> Option<Evict> {
    let evict = exact::<BorrowedEvict<'_>>(payload)?;
    Some(Evict {
        uid: shared_uid(payload, evict.uid.0)?,
        node: evict.node,
        generation: evict.generation,
        seq: evict.seq,
    })
}

pub(crate) fn decode_sync(payload: &Bytes) -> Option<SyncFrame> {
    let frame = exact::<BorrowedSyncFrame<'_>>(payload)?;
    Some(match frame {
        BorrowedSyncFrame::Begin {
            node,
            generation,
            revision,
            count,
        } => SyncFrame::Begin {
            node,
            generation,
            revision,
            count,
        },
        BorrowedSyncFrame::Entry {
            node,
            generation,
            revision,
            uid,
            seq,
        } => SyncFrame::Entry {
            node,
            generation,
            revision,
            uid: shared_uid(payload, uid.0)?,
            seq,
        },
        BorrowedSyncFrame::End {
            node,
            generation,
            revision,
            count,
        } => SyncFrame::End {
            node,
            generation,
            revision,
            count,
        },
        BorrowedSyncFrame::Empty {
            node,
            generation,
            revision,
        } => SyncFrame::Empty {
            node,
            generation,
            revision,
        },
        // 未知 close code 说明对端版本与本机不一致，整帧按解码失败拒绝。
        BorrowedSyncFrame::Disconnect {
            node,
            generation,
            seq,
            uid,
            code,
        } => {
            kxed_core::CloseReason::from_code(code)?;
            SyncFrame::Disconnect {
                node,
                generation,
                seq,
                uid: shared_uid(payload, uid.0)?,
                code,
            }
        }
        BorrowedSyncFrame::Topic(frame) => {
            if !frame.valid() {
                return None;
            }
            SyncFrame::Topic(frame)
        }
    })
}

/// 远端 uid 与本机 `connect` 守同一个上限，本机发不出的 uid 也不能经对端写进路由表。
fn shared_uid(payload: &Bytes, uid: &[u8]) -> Option<Uid> {
    if uid.len() > MAX_UID_BYTES {
        return None;
    }
    let start = (uid.as_ptr() as usize).checked_sub(payload.as_ptr() as usize)?;
    let end = start.checked_add(uid.len())?;
    (end <= payload.len()).then(|| Uid(payload.slice(start..end)))
}
