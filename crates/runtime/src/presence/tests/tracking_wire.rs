//! 成员跟踪帧（`SyncFrame::Topic`）的 postcard 字节，自 `HELLO_VERSION` 15 起钉住。字节变化必须抬升版本并追加 `PINNED` 项，否则混版本进程只会在解码处丢帧，各自的副本静默缺成员。

use crate::fabric::Uid;
use crate::presence::runtime::decode_sync;
use crate::presence::tracking::{TopicFrame, Tracked};
use crate::presence::types::SyncFrame;
use bytes::Bytes;

/// node 取 2^64，钉住 u128 NodeId 的 varint 宽度（十字节 `80808080808080808002`）。
const NODE: u128 = 1 << 64;

/// 每个 Hello 版本记录当时的字节，新版本追加在末尾；最后一项必须是当前的 `HELLO_VERSION`。
const PINNED: &[(u8, &[(&str, &str)])] = &[
    (15, SINCE_15),
    (16, SINCE_15),
    (17, SINCE_15),
    (18, SINCE_15),
    (19, SINCE_15),
];

/// 前缀 `05` 是 `SyncFrame::Topic` 的变体号，其后是 `TopicFrame` 的变体号；条目是 topic `t`、conn 3、uid `u1`、meta `{}`。
const SINCE_15: &[(&str, &str)] = &[
    (
        "Track",
        concat!(
            "0500",
            "80808080808080808002",
            "02",
            "04",
            "0174",
            "03",
            "027531",
            "027b7d"
        ),
    ),
    (
        "Untrack",
        concat!("0501", "80808080808080808002", "02", "04", "0174", "03"),
    ),
    (
        "Digest",
        concat!("0502", "80808080808080808002", "02", "04"),
    ),
    ("Request", concat!("0503", "80808080808080808002", "02")),
    (
        "Begin",
        concat!("0504", "80808080808080808002", "02", "04", "05"),
    ),
    (
        "Entries",
        concat!(
            "0505",
            "80808080808080808002",
            "02",
            "04",
            "01",
            "0174",
            "03",
            "027531",
            "027b7d"
        ),
    ),
    (
        "End",
        concat!("0506", "80808080808080808002", "02", "04", "05"),
    ),
];

fn item() -> Tracked {
    Tracked {
        topic: "t".to_owned(),
        conn: 3,
        uid: Uid(Bytes::from_static(b"u1")),
        meta: Bytes::from_static(b"{}"),
    }
}

fn samples() -> Vec<(&'static str, SyncFrame)> {
    let (node, generation, version, count) = (NODE, 2, 4, 5);
    let frames = vec![
        (
            "Track",
            TopicFrame::Track {
                node,
                generation,
                version,
                item: item(),
            },
        ),
        (
            "Untrack",
            TopicFrame::Untrack {
                node,
                generation,
                version,
                topic: "t".to_owned(),
                conn: 3,
            },
        ),
        (
            "Digest",
            TopicFrame::Digest {
                node,
                generation,
                version,
            },
        ),
        ("Request", TopicFrame::Request { node, generation }),
        (
            "Begin",
            TopicFrame::Begin {
                node,
                generation,
                version,
                count,
            },
        ),
        (
            "Entries",
            TopicFrame::Entries {
                node,
                generation,
                version,
                items: vec![item()],
            },
        ),
        (
            "End",
            TopicFrame::End {
                node,
                generation,
                version,
                count,
            },
        ),
    ];
    frames
        .into_iter()
        .map(|(name, frame)| (name, SyncFrame::Topic(frame)))
        .collect()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn unhex(text: &str) -> Vec<u8> {
    let pair = |chunk: &[u8]| u8::from_str_radix(std::str::from_utf8(chunk).unwrap(), 16).unwrap();
    text.as_bytes().chunks(2).map(pair).collect()
}

#[test]
fn tracking_wire_bytes_are_pinned_to_hello_version() {
    let (latest, pinned) = *PINNED.last().expect("at least one pinned version");
    assert_eq!(
        latest,
        crate::fabric::HELLO_VERSION,
        "the newest PINNED entry must be the current HELLO_VERSION; append one when it is bumped"
    );
    let actual = samples();
    let actual_names: Vec<&str> = actual.iter().map(|(name, _)| *name).collect();
    let pinned_names: Vec<&str> = pinned.iter().map(|(name, _)| *name).collect();
    assert_eq!(
        actual_names, pinned_names,
        "every sample needs a pinned encoding"
    );
    for ((name, frame), (_, bytes)) in actual.iter().zip(pinned) {
        let encoded = hex(&postcard::to_allocvec(frame).expect("sample encodes"));
        assert_eq!(
            encoded.as_str(),
            *bytes,
            "{name} wire bytes changed: bump crate::fabric::HELLO_VERSION, append a PINNED entry and record it in CHANGELOG.md"
        );
        let decoded = decode_sync(&Bytes::from(unhex(bytes)));
        assert_eq!(
            decoded.as_ref(),
            Some(frame),
            "pinned {name} bytes decode to the sample"
        );
    }
}

#[test]
fn frames_that_break_the_tracking_limits_do_not_decode() {
    let decode = |frame: TopicFrame| {
        decode_sync(&Bytes::from(
            postcard::to_allocvec(&SyncFrame::Topic(frame)).unwrap(),
        ))
    };
    let track = |item: Tracked| TopicFrame::Track {
        node: NODE,
        generation: 2,
        version: 1,
        item,
    };
    let not_json = Tracked {
        meta: Bytes::from_static(b"{"),
        ..item()
    };
    let long_meta = Tracked {
        meta: Bytes::from(vec![b'1'; crate::presence::MAX_PRESENCE_META_BYTES + 1]),
        ..item()
    };
    let empty_topic = Tracked {
        topic: String::new(),
        ..item()
    };
    for invalid in [not_json, long_meta, empty_topic] {
        assert_eq!(decode(track(invalid)), None);
    }
    let too_many = TopicFrame::Begin {
        node: NODE,
        generation: 2,
        version: 1,
        count: crate::presence::MAX_TRACKED_PRESENCES as u64 + 1,
    };
    assert_eq!(decode(too_many), None);
    let empty_entries = TopicFrame::Entries {
        node: NODE,
        generation: 2,
        version: 1,
        items: Vec::new(),
    };
    assert_eq!(decode(empty_entries), None);
    assert!(decode(track(item())).is_some());
}
