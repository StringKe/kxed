//! `fuzz/` 的入口：对端发来的 put、evict 与 sync 帧（含成员跟踪帧）走生产解码路径，违反不变式时 panic 交给 libFuzzer 记录。
//! postcard 接受冗长 varint，同一个值有多种字节形式，所以不变式是「重编码后解回同一个值」。

use crate::fabric::Uid;
use crate::presence::runtime::{decode_evict, decode_put, decode_sync};
use crate::presence::tracking::{TopicFrame, Tracked};
use crate::presence::types::{Evict, Put, SyncFrame, MAX_UID_BYTES};
use bytes::Bytes;
use serde::Serialize;
use std::fmt::Debug;

/// 首字节选帧类型，其余字节是帧本身。
pub fn peer_frame(data: &[u8]) -> bool {
    let Some((selector, wire)) = data.split_first() else {
        return false;
    };
    let payload = Bytes::copy_from_slice(wire);
    match selector % 3 {
        0 => decode_put(&payload).is_some_and(|put| {
            borrowed_uid(&payload, &put.uid);
            round_trip(&put, decode_put)
        }),
        1 => decode_evict(&payload).is_some_and(|evict| {
            borrowed_uid(&payload, &evict.uid);
            round_trip(&evict, decode_evict)
        }),
        _ => decode_sync(&payload).is_some_and(|frame| {
            if let SyncFrame::Entry { uid, .. } | SyncFrame::Disconnect { uid, .. } = &frame {
                borrowed_uid(&payload, uid);
            }
            round_trip(&frame, decode_sync)
        }),
    }
}

/// uid 是原 payload 的零拷贝切片，必须落在 payload 之内且不超过本机 uid 上限。
fn borrowed_uid(payload: &Bytes, uid: &Uid) {
    let start = payload.as_ptr() as usize;
    let at = uid.0.as_ptr() as usize;
    assert!(uid.0.is_empty() || (at >= start && at + uid.0.len() <= start + payload.len()));
    assert!(uid.0.len() <= MAX_UID_BYTES);
}

fn round_trip<T: Serialize + PartialEq + Debug>(
    value: &T,
    decode: fn(&Bytes) -> Option<T>,
) -> bool {
    let encoded = Bytes::from(postcard::to_allocvec(value).expect("a decoded frame re-encodes"));
    assert_eq!(decode(&encoded).as_ref(), Some(value));
    true
}

/// 每种帧一个合法样本，首字节与 `peer_frame` 的选择一致。
pub fn seeds() -> Vec<(&'static str, Vec<u8>)> {
    let uid = Uid::from("alice");
    let put = Put {
        uid: uid.clone(),
        node: 7,
        generation: 1,
        seq: 2,
    };
    let evict = Evict {
        uid: uid.clone(),
        node: 7,
        generation: 1,
        seq: 3,
    };
    let frames = [
        SyncFrame::Begin {
            node: 7,
            generation: 1,
            revision: 4,
            count: 1,
        },
        SyncFrame::Entry {
            node: 7,
            generation: 1,
            revision: 4,
            uid,
            seq: 2,
        },
        SyncFrame::End {
            node: 7,
            generation: 1,
            revision: 4,
            count: 1,
        },
        SyncFrame::Empty {
            node: 7,
            generation: 1,
            revision: 5,
        },
        SyncFrame::Disconnect {
            node: 7,
            generation: 1,
            seq: 6,
            uid: Uid::from("alice"),
            code: 4001,
        },
    ];
    let mut seeds = vec![seed(0, &put), seed(1, &evict)];
    seeds.extend(frames.iter().map(|frame| seed(2, frame)));
    seeds.extend(topic_frames().iter().map(|frame| seed(2, frame)));
    seeds
}

fn topic_frames() -> Vec<SyncFrame> {
    let item = Tracked {
        topic: "presence.room".to_owned(),
        conn: 3,
        uid: Uid::from("alice"),
        meta: Bytes::from_static(br#"{"name":"Alice"}"#),
    };
    let (node, generation, version) = (7, 1, 2);
    [
        TopicFrame::Track {
            node,
            generation,
            version,
            item: item.clone(),
        },
        TopicFrame::Untrack {
            node,
            generation,
            version,
            topic: item.topic.clone(),
            conn: item.conn,
        },
        TopicFrame::Digest {
            node,
            generation,
            version,
        },
        TopicFrame::Request { node, generation },
        TopicFrame::Begin {
            node,
            generation,
            version,
            count: 1,
        },
        TopicFrame::Entries {
            node,
            generation,
            version,
            items: vec![item],
        },
        TopicFrame::End {
            node,
            generation,
            version,
            count: 1,
        },
    ]
    .into_iter()
    .map(SyncFrame::Topic)
    .collect()
}

fn seed<T: Serialize>(selector: u8, value: &T) -> (&'static str, Vec<u8>) {
    let mut bytes = vec![selector];
    bytes.extend(postcard::to_allocvec(value).expect("seed encodes"));
    ("presence_peer_frame", bytes)
}
