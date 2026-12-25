//! Presence 控制帧、成员查询与推送帧的 postcard 字节。这些类型不进 wire 形状表，布局一变，混版本进程只会在解码处丢帧，成员查询把整个对端计为 unreachable；字节变化必须抬升 `HELLO_VERSION`，让 Hello 握手拒绝混版本对端。

use crate::fabric::Uid;
use crate::presence::ClientFrame;
use crate::presence::members::{
    MembersQuery, MembersReply, decode_query, decode_reply, encode_query, encode_reply,
};
use crate::presence::types::{Evict, Put, SyncFrame};
use bytes::Bytes;
use serde::Serialize;

/// node 取 2^64，钉住 u128 NodeId 的 varint 宽度（十字节 `80808080808080808002`）。
const NODE: u128 = 1 << 64;

/// 每个 Hello 版本记录当时的字节，新版本追加在末尾；最后一项必须是当前的 `HELLO_VERSION`。
/// 版本 11 只改了 Event payload 编码，Presence 帧字节与版本 10 相同；版本 13 只改了 `AppErr`；版本 14 追加按 uid 断开的 `SyncFrame::Disconnect`；版本 15 追加成员跟踪的 `SyncFrame::Topic`，这些帧的字节钉在 `tracking_wire.rs`，下表各帧不变。
const PINNED: &[(u8, &[(&str, &str)])] = &[
    (10, SINCE_10),
    (11, SINCE_10),
    (12, SINCE_10),
    (13, SINCE_10),
    (14, SINCE_14),
    (15, SINCE_14),
    (16, SINCE_14),
    (17, SINCE_14),
    (18, SINCE_14),
    (19, SINCE_14),
];

const SINCE_14: &[(&str, &str)] = &[
    ("Put", concat!("027531", "80808080808080808002", "02", "03")),
    (
        "Evict",
        concat!("027531", "80808080808080808002", "02", "03"),
    ),
    (
        "SyncFrame::Begin",
        concat!("00", "80808080808080808002", "02", "04", "05"),
    ),
    (
        "SyncFrame::Entry",
        concat!("01", "80808080808080808002", "02", "04", "027531", "03"),
    ),
    (
        "SyncFrame::End",
        concat!("02", "80808080808080808002", "02", "04", "05"),
    ),
    (
        "SyncFrame::Empty",
        concat!("03", "80808080808080808002", "02", "04"),
    ),
    (
        "SyncFrame::Disconnect",
        concat!("04", "80808080808080808002", "02", "03", "027531", "a11f"),
    ),
    ("MembersQuery", concat!("04726f6f6d", "8008")),
    ("MembersReply", concat!("02", "027531", "027532", "00")),
    ("MembersReply truncated", concat!("00", "01")),
    (
        "ClientFrame::Event",
        concat!(
            "00", "07070707", "07070707", "07070707", "07070707", "026869"
        ),
    ),
    ("ClientFrame::Bytes", concat!("01", "03726177")),
];

const SINCE_10: &[(&str, &str)] = &[
    ("Put", concat!("027531", "80808080808080808002", "02", "03")),
    (
        "Evict",
        concat!("027531", "80808080808080808002", "02", "03"),
    ),
    (
        "SyncFrame::Begin",
        concat!("00", "80808080808080808002", "02", "04", "05"),
    ),
    (
        "SyncFrame::Entry",
        concat!("01", "80808080808080808002", "02", "04", "027531", "03"),
    ),
    (
        "SyncFrame::End",
        concat!("02", "80808080808080808002", "02", "04", "05"),
    ),
    (
        "SyncFrame::Empty",
        concat!("03", "80808080808080808002", "02", "04"),
    ),
    ("MembersQuery", concat!("04726f6f6d", "8008")),
    ("MembersReply", concat!("02", "027531", "027532", "00")),
    ("MembersReply truncated", concat!("00", "01")),
    (
        "ClientFrame::Event",
        concat!(
            "00", "07070707", "07070707", "07070707", "07070707", "026869"
        ),
    ),
    ("ClientFrame::Bytes", concat!("01", "03726177")),
];

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn encoded(value: &impl Serialize) -> String {
    hex(&postcard::to_allocvec(value).expect("sample encodes"))
}

fn unhex(text: &str) -> Vec<u8> {
    let pair = |chunk: &[u8]| u8::from_str_radix(std::str::from_utf8(chunk).unwrap(), 16).unwrap();
    text.as_bytes().chunks(2).map(pair).collect()
}

fn uid(text: &'static str) -> Uid {
    Uid(Bytes::from_static(text.as_bytes()))
}

fn pinned(name: &str) -> Vec<u8> {
    let (_, entries) = PINNED.last().expect("at least one pinned version");
    unhex(
        entries
            .iter()
            .find(|(entry, _)| *entry == name)
            .expect("pinned sample")
            .1,
    )
}

fn samples() -> Vec<(&'static str, String)> {
    let (generation, revision, count, seq) = (2, 4, 5, 3);
    vec![
        (
            "Put",
            encoded(&Put {
                uid: uid("u1"),
                node: NODE,
                generation,
                seq,
            }),
        ),
        (
            "Evict",
            encoded(&Evict {
                uid: uid("u1"),
                node: NODE,
                generation,
                seq,
            }),
        ),
        (
            "SyncFrame::Begin",
            encoded(&SyncFrame::Begin {
                node: NODE,
                generation,
                revision,
                count,
            }),
        ),
        (
            "SyncFrame::Entry",
            encoded(&SyncFrame::Entry {
                node: NODE,
                generation,
                revision,
                uid: uid("u1"),
                seq,
            }),
        ),
        (
            "SyncFrame::End",
            encoded(&SyncFrame::End {
                node: NODE,
                generation,
                revision,
                count,
            }),
        ),
        (
            "SyncFrame::Empty",
            encoded(&SyncFrame::Empty {
                node: NODE,
                generation,
                revision,
            }),
        ),
        (
            "SyncFrame::Disconnect",
            encoded(&SyncFrame::Disconnect {
                node: NODE,
                generation,
                seq,
                uid: uid("u1"),
                code: kxed_core::CloseReason::Unauthorized.code(),
            }),
        ),
        ("MembersQuery", hex(&encode_query("room", 1024))),
        (
            "MembersReply",
            hex(&encode_reply(vec![uid("u1"), uid("u2")], false)),
        ),
        (
            "MembersReply truncated",
            hex(&encode_reply(Vec::new(), true)),
        ),
        (
            "ClientFrame::Event",
            hex(&ClientFrame::event([7; 16], Bytes::from_static(b"hi"))
                .encode()
                .unwrap()),
        ),
        (
            "ClientFrame::Bytes",
            hex(&ClientFrame::Bytes(Bytes::from_static(b"raw"))
                .encode()
                .unwrap()),
        ),
    ]
}

#[test]
fn presence_wire_bytes_are_pinned_to_hello_version() {
    let (latest, pinned) = *PINNED.last().expect("at least one pinned version");
    assert!(
        PINNED.windows(2).all(|pair| pair[0].0 < pair[1].0),
        "PINNED versions must ascend"
    );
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
    for ((name, bytes), (_, pinned)) in actual.iter().zip(pinned) {
        assert_eq!(
            bytes.as_str(),
            *pinned,
            "{name} wire bytes changed: mixed-version nodes can no longer decode each other; bump crate::fabric::HELLO_VERSION, append a PINNED entry and record it in CHANGELOG.md"
        );
    }
}

#[test]
fn pinned_member_and_push_bytes_decode_to_the_sampled_values() {
    let query = MembersQuery {
        topic: "room".to_owned(),
        limit: 1024,
    };
    assert_eq!(decode_query(&pinned("MembersQuery")), Some(query));
    let reply = MembersReply {
        uids: vec![uid("u1"), uid("u2")],
        truncated: false,
    };
    assert_eq!(decode_reply(&pinned("MembersReply"), 2), Some(reply));
    let truncated = MembersReply {
        uids: Vec::new(),
        truncated: true,
    };
    assert_eq!(
        decode_reply(&pinned("MembersReply truncated"), 1),
        Some(truncated)
    );
    let event = ClientFrame::event([7; 16], Bytes::from_static(b"hi"));
    assert_eq!(
        ClientFrame::decode(&pinned("ClientFrame::Event")).unwrap(),
        event
    );
    let raw = ClientFrame::Bytes(Bytes::from_static(b"raw"));
    assert_eq!(
        ClientFrame::decode(&pinned("ClientFrame::Bytes")).unwrap(),
        raw
    );
}
