//! Fabric wire 字节的 golden：preamble、Noise 参数、Hello、全部 Frame、放置探针 payload、
//! gossip header 与 kv、kind/flag 常量。任何一段变化都必须抬升 `HELLO_VERSION` 并在 `PINNED` 末尾追加新版本的指纹。

use crate::auth::{FabricKey, FabricKeyring};
use crate::codec::*;
use crate::handle::ProbeFrame;
use crate::membership::{
    capability_gossip_value, key, placement_silent_gossip_value, placement_view_gossip_value,
    task_gate_gossip_value, write_header, GossipKeys, GOSSIP_HEADER_LEN,
};
use crate::session::{
    decode_hello, encode_hello, preamble, PeerHello, NOISE_PARAMS, PROLOGUE_CONTEXT,
};
use crate::types::*;
use crate::wire_shape::{WireShape, WireShapes};
use crate::{ReplyParts, TaskAdmissionGates, HELLO_VERSION};
use bytes::Bytes;
use kxed_core::SecretString;

/// 每个 Hello 版本对应的 wire 指纹（blake3，十六进制）。只追加，不改已有项。
const PINNED: &[(u8, &str)] = &[
    (
        7,
        "3c57754e1bbf006a58a3bcd49113cf5d9867d9feb145aeb9b065512daad3b6a7",
    ),
    (
        8,
        "479b7c314562f2ca004c1ed20180ef7c27e0acdf363265fb27410c6fffe52229",
    ),
    (
        9,
        "2affdfff244e16eed449f5c6f6e0ceb020f3379fd978725775939fdc1423ac50",
    ),
    (
        10,
        "aeb0eb07cdef70d8a87627f3c34d181fd0b42b54eff02595efada3c372b09eb2",
    ),
    (
        11,
        "59131d1e071075e8ae88208eb4d7b183879c782c96399fb995d421fc4280772b",
    ),
    (
        12,
        "7428a89c5467384ee5880b38afd2e7c9b042eb80519eda15880daf30e6c6ecb3",
    ),
    (
        13,
        "dbc27e9d963706c028db67b71dd6b766101463ac0756e5a38030f4772705a010",
    ),
    (
        14,
        "161ce9ae8e0c61d1d00546c6c2487932dc29443696c8fb26c28b196115b71245",
    ),
];

/// 固定 PSK、集群名、salt 与计数器下的 gossip header：同时钉住布局与 key_id、cluster_tag 的派生 context。
fn gossip_header() -> Vec<u8> {
    let key = FabricKey::from_secret(&SecretString::from("golden-shared-secret-0123456789abc"));
    let mut header = vec![0u8; GOSSIP_HEADER_LEN];
    let keys = GossipKeys::new(&FabricKeyring::single(key), "kxed");
    write_header(&mut header, &keys, &[0x11; 16], 5);
    header
}

const Z: &str = "00000000000000000000000000000000";
const NODE: &str = "02010000000000000000000000000000";
const NO_DEST_LENS: &str = "000000000000";

/// 低字节为 `low` 的 u128 小端十六进制。
fn id(low: u8) -> String {
    format!("{low:02x}{}", &Z[2..])
}

fn hello() -> (PeerHello, WireShapes) {
    let hello = PeerHello {
        node: NodeId(0x0102),
        generation: 3,
        capabilities: NodeCapabilities::ALL,
        task_gates: TaskAdmissionGates::OPEN,
    };
    let shapes = WireShapes::new(vec![WireShape {
        id: 40,
        shape: 0x1122_3344_5566_7788,
    }])
    .unwrap();
    (hello, shapes)
}

fn envelope(id: u128, corr: u128, kind: u16) -> Envelope {
    Envelope {
        id,
        corr,
        kind,
        dest: Dest::Node(NodeId(0x0102)),
        payload: Bytes::from_static(b"hi"),
        want_ack: false,
        trace: None,
        source: None,
        source_generation: None,
        route_applied: false,
    }
}

/// trace id、span id、flags 各段取不同字节，布局错位时 golden 能定位到具体段。
fn trace() -> [u8; TRACE_LEN] {
    std::array::from_fn(|index| 0xa0 + index as u8)
}

#[rustfmt::skip]
fn frames() -> Vec<(&'static str, Frame)> {
    let plain = |envelope| EnvelopeParts::plain(envelope).unwrap();
    let acked = Envelope { want_ack: true, ..envelope(0x10, 0, 40) };
    let traced = |envelope| Envelope { trace: Some(trace()), ..envelope };
    let segmented = EnvelopeParts::segmented(envelope(0x10, 0, KIND_PLUGIN_SESSION), Bytes::from_static(b"m")).unwrap();
    let reply = ReplyParts::plain(Bytes::from_static(b"ok")).unwrap();
    vec![
        ("tell", Frame::Tell(plain(envelope(0x10, 0, 40)))),
        ("tell want_ack", Frame::Tell(plain(acked))),
        ("tell metadata", Frame::Tell(segmented)),
        ("ask", Frame::Ask(plain(envelope(0x11, 0x11, 40)))),
        ("tell trace", Frame::Tell(plain(traced(envelope(0x10, 0, 40))))),
        ("ask trace", Frame::Ask(plain(traced(envelope(0x11, 0x11, 40))))),
        ("reply", Frame::Reply { corr: 0x11, ok: true, parts: reply }),
        ("reply too large", Frame::ReplyTooLarge { corr: 0x11 }),
        ("reject ask", Frame::Reject { id: 0x12, ask: true, reason: Reject::NoRoute }),
        ("reject tell", Frame::Reject { id: 0x13, ask: false, reason: Reject::Busy }),
        ("credit", Frame::Credit(256)),
        ("cancel ask", Frame::CancelAsk { corr: 0x14 }),
        ("departing", Frame::Departing),
    ]
}

/// 全部 wire 段，按固定顺序；golden 与指纹都从这里取字节。
fn sections() -> Vec<(String, Vec<u8>)> {
    let (local, shapes) = hello();
    let mut sections = vec![
        ("preamble".to_owned(), preamble().to_vec()),
        (
            "noise".to_owned(),
            [NOISE_PARAMS.as_bytes(), PROLOGUE_CONTEXT].concat(),
        ),
        ("hello".to_owned(), encode_hello(local, &shapes)),
        ("gossip header".to_owned(), gossip_header()),
    ];
    for (name, frame) in frames() {
        sections.push((format!("frame {name}"), encode(&frame).to_vec()));
    }
    sections.push((
        "frame ack batch".to_owned(),
        encode_ack_batch(&[0x21, 0x22]).to_vec(),
    ));
    let probe = ProbeFrame {
        digest: 0x0102_0304_0506_0708,
        stamp: 9,
        echo: 10,
    };
    sections.push(("placement view payload".to_owned(), probe.encode().to_vec()));
    for (name, text) in gossip_values() {
        sections.push((format!("gossip {name}"), text.into_bytes()));
    }
    let kinds: Vec<u8> = KINDS
        .iter()
        .flat_map(|(_, kind, _)| kind.to_le_bytes())
        .collect();
    sections.push(("kinds".to_owned(), kinds));
    let flags: Vec<u8> = FLAGS.iter().map(|(_, flag, _)| *flag).collect();
    sections.push(("flags".to_owned(), flags));
    let dests: Vec<u8> = DESTS
        .iter()
        .flat_map(|(_, dest, _)| dest.to_le_bytes())
        .collect();
    sections.push(("destination types".to_owned(), dests));
    sections
}

fn gossip_values() -> Vec<(&'static str, String)> {
    let keys = [
        key::FABRIC_ADDR,
        key::CAPABILITIES,
        key::QUEUE_DEPTH,
        key::CONN_COUNT,
        key::ACCEPTING,
        key::TASK_GATES,
        key::RESIDENT_HOSTING,
        key::WORK_INTAKE,
        key::PLACEMENT_VIEW,
        key::PLACEMENT_SILENT,
    ];
    vec![
        ("keys", keys.join(",")),
        (
            "capabilities",
            capability_gossip_value(NodeCapabilities::ALL),
        ),
        (
            "task gates",
            task_gate_gossip_value(TaskAdmissionGates::OPEN),
        ),
        (
            "placement view",
            placement_view_gossip_value(0x0102_0304_0506_0708),
        ),
        (
            "placement silent",
            placement_silent_gossip_value(&[NodeId(3), NodeId(0xab)]),
        ),
    ]
}

#[rustfmt::skip]
const KINDS: &[(&str, u16, u16)] = &[
    ("KIND_JOB_STEAL", KIND_JOB_STEAL, 1), ("KIND_CRON_SEEN", KIND_CRON_SEEN, 2),
    ("KIND_PRESENCE_PUT", KIND_PRESENCE_PUT, 3), ("KIND_PRESENCE_EVICT", KIND_PRESENCE_EVICT, 4),
    ("KIND_EVENT", KIND_EVENT, 5), ("KIND_BROADCAST", KIND_BROADCAST, 6),
    ("KIND_CONNECTION_PUSH", KIND_CONNECTION_PUSH, 7), ("KIND_PRESENCE_SYNC", KIND_PRESENCE_SYNC, 8),
    ("KIND_BROADCAST_EVENT", KIND_BROADCAST_EVENT, 9), ("KIND_CONNECTION_EVENT", KIND_CONNECTION_EVENT, 10),
    ("KIND_JOB_DELAY_SCHEDULE", KIND_JOB_DELAY_SCHEDULE, 11), ("KIND_JOB_DELAY_CANCEL", KIND_JOB_DELAY_CANCEL, 12),
    ("KIND_TASK_ROOT_ADMIT", KIND_TASK_ROOT_ADMIT, 13), ("KIND_TASK_CHILD_ADMIT", KIND_TASK_CHILD_ADMIT, 14),
    ("KIND_TASK_EXECUTE", KIND_TASK_EXECUTE, 15), ("KIND_TASK_SETTLE", KIND_TASK_SETTLE, 16),
    ("KIND_TASK_CANCEL", KIND_TASK_CANCEL, 17), ("KIND_TASK_STATUS", KIND_TASK_STATUS, 18),
    ("KIND_TASK_RESULT", KIND_TASK_RESULT, 19), ("KIND_TASK_TIMER_HANDOFF", KIND_TASK_TIMER_HANDOFF, 20),
    ("KIND_TASK_CRON_ADMIT", KIND_TASK_CRON_ADMIT, 21), ("KIND_TASK_CRON_CANCEL", KIND_TASK_CRON_CANCEL, 22),
    ("KIND_TASK_CRON_LOOKUP", KIND_TASK_CRON_LOOKUP, 23), ("KIND_TASK_CRON_OCCURRENCES", KIND_TASK_CRON_OCCURRENCES, 24),
    ("KIND_TASK_CRON_SEEN_HANDOFF", KIND_TASK_CRON_SEEN_HANDOFF, 25), ("KIND_RESIDENT_CALL", KIND_RESIDENT_CALL, 26),
    ("KIND_RESIDENT_NOTIFY", KIND_RESIDENT_NOTIFY, 27), ("KIND_RESIDENT_RELEASE", KIND_RESIDENT_RELEASE, 28),
    ("KIND_PLUGIN_SESSION", KIND_PLUGIN_SESSION, 29), ("KIND_PLACEMENT_VIEW", KIND_PLACEMENT_VIEW, 30),
    ("KIND_NODE_STAT", KIND_NODE_STAT, 31), ("KIND_RESERVED", KIND_RESERVED, 32),
];

#[rustfmt::skip]
const FLAGS: &[(&str, u8, u8)] = &[
    ("FLAG_TELL", FLAG_TELL, 0), ("FLAG_ASK", FLAG_ASK, 1), ("FLAG_REPLY", FLAG_REPLY, 2),
    ("FLAG_ACK_BATCH", FLAG_ACK_BATCH, 3), ("FLAG_REJECT", FLAG_REJECT, 4), ("FLAG_CREDIT", FLAG_CREDIT, 5),
    ("FLAG_CANCEL_ASK", FLAG_CANCEL_ASK, 6), ("FLAG_DEPARTING", FLAG_DEPARTING, 7),
    ("FLAG_WANT_ACK", FLAG_WANT_ACK, 8), ("FLAG_HAS_TRACE", FLAG_HAS_TRACE, 16), ("FLAG_TYPE_MASK", FLAG_TYPE_MASK, 7),
];

#[rustfmt::skip]
const DESTS: &[(&str, u16, u16)] = &[("DEST_NODE", DEST_NODE, 0), ("DEST_USER", DEST_USER, 1), ("DEST_TOPIC", DEST_TOPIC, 2)];

#[rustfmt::skip]
fn golden_bytes() -> Vec<(&'static str, String)> {
    let hello = ["070000", NODE, "0300000000000000", "03", "0100", "2800000000000000", "8877665544332211"].concat();
    let header = |rest: &str, flags: &str, kind: &str, id: &str, corr: &str| [rest, flags, "00", kind, id, corr].concat();
    let node_tell = |flags: &str| [header("3c000000", flags, "2800", &id(0x10), Z), "0000".into(), "1000".into(), "0000".into(), NODE.into(), "6869".into()].concat();
    let trace = const_hex::encode(trace());
    vec![
        ("preamble", "4b58454e0e".into()),
        ("frame tell trace", [header("55000000", "10", "2800", &id(0x10), Z), "0000".into(), "1000".into(), "0000".into(), trace.clone(), NODE.into(), "6869".into()].concat()),
        ("frame ask trace", [header("55000000", "11", "2800", &id(0x11), &id(0x11)), "0000".into(), "1000".into(), "0000".into(), trace, NODE.into(), "6869".into()].concat()),
        ("hello", hello),
        ("frame tell", node_tell("00")),
        ("frame tell want_ack", node_tell("08")),
        ("frame tell metadata", [header("3d000000", "00", "1d00", &id(0x10), Z), "0000".into(), "1000".into(), "0100".into(), NODE.into(), "6d".into(), "6869".into()].concat()),
        ("frame ask", [header("3c000000", "01", "2800", &id(0x11), &id(0x11)), "0000".into(), "1000".into(), "0000".into(), NODE.into(), "6869".into()].concat()),
        ("frame reply", [header("2c000000", "02", "0000", Z, &id(0x11)), NO_DEST_LENS.into(), "6f6b".into()].concat()),
        ("frame reply too large", [header("2a000000", "02", "0200", Z, &id(0x11)), NO_DEST_LENS.into()].concat()),
        ("frame reject ask", [header("2a000000", "04", "0200", Z, &id(0x12)), NO_DEST_LENS.into()].concat()),
        ("frame reject tell", [header("2a000000", "04", "0000", &id(0x13), Z), NO_DEST_LENS.into()].concat()),
        ("frame credit", [header("2e000000", "05", "0000", Z, Z), NO_DEST_LENS.into(), "00010000".into()].concat()),
        ("frame cancel ask", [header("2a000000", "06", "0000", Z, &id(0x14)), NO_DEST_LENS.into()].concat()),
        ("frame departing", [header("2a000000", "07", "0000", Z, Z), NO_DEST_LENS.into()].concat()),
        ("frame ack batch", [header("4c000000", "03", "0000", Z, Z), NO_DEST_LENS.into(), "0200".into(), id(0x21), id(0x22)].concat()),
        ("placement view payload", "080706050403020109000000000000000a00000000000000".into()),
    ]
}

#[test]
fn hello_and_frame_bytes_match_the_golden() {
    let sections = sections();
    for (name, expected) in golden_bytes() {
        let (_, bytes) = sections
            .iter()
            .find(|(section, _)| section == name)
            .unwrap_or_else(|| panic!("missing section {name}"));
        assert_eq!(
            const_hex::encode(bytes),
            expected,
            "wire bytes of {name} changed"
        );
    }
    let (local, shapes) = hello();
    let encoded = encode_hello(local, &shapes);
    assert_eq!(decode_hello(&encoded).unwrap(), (local, shapes));
    let header = gossip_header();
    assert_eq!(&header[..4], b"KXG\x0e");
    assert_eq!(&header[20..36], &[0x11; 16]);
    assert_eq!(&header[36..], &5u64.to_be_bytes());
    for (name, frame) in frames() {
        let contiguous = encode(&frame);
        let wire = encode_wire(frame);
        let joined: Vec<u8> = (0..WIRE_SEGMENTS)
            .flat_map(|index| wire.segment(index).to_vec())
            .collect();
        assert_eq!(
            joined,
            contiguous.to_vec(),
            "segmented and contiguous encodings of {name} differ"
        );
    }
}

#[test]
fn gossip_values_and_kind_numbers_match_the_golden() {
    let golden = [
        ("keys", "fabric_addr,capabilities,queue_depth,conn_count,accepting,task_gates,resident_hosting,work_intake,placement_view,placement_silent"),
        ("capabilities", "000007"),
        ("task gates", "03"),
        ("placement view", "0102030405060708"),
        ("placement silent", "00000000000000000000000000000003,000000000000000000000000000000ab"),
    ];
    assert_eq!(
        gossip_values(),
        golden.map(|(name, text)| (name, text.to_owned())).to_vec()
    );
    for (name, value, expected) in KINDS {
        assert_eq!(value, expected, "{name} changed");
    }
    for (name, value, expected) in FLAGS {
        assert_eq!(value, expected, "{name} changed");
    }
    for (name, value, expected) in DESTS {
        assert_eq!(value, expected, "{name} changed");
    }
}

#[test]
fn wire_fingerprint_is_pinned_to_hello_version() {
    let mut hasher = blake3::Hasher::new();
    for (name, bytes) in sections() {
        hasher.update(name.as_bytes());
        hasher.update(&(bytes.len() as u64).to_le_bytes());
        hasher.update(&bytes);
    }
    let digest = hasher.finalize().to_hex().to_string();
    let (latest, pinned) = *PINNED.last().expect("at least one pinned version");
    assert_eq!(
        latest, HELLO_VERSION,
        "the newest PINNED entry must be the current HELLO_VERSION; append ({HELLO_VERSION}, \"{digest}\")"
    );
    for (index, (version, fingerprint)) in PINNED.iter().enumerate() {
        assert!(
            PINNED[..index]
                .iter()
                .all(|(earlier, other)| earlier < version && other != fingerprint),
            "PINNED versions must ascend and fingerprints must differ"
        );
    }
    assert_eq!(
        pinned, digest,
        "wire bytes changed: bump HELLO_VERSION and append a new PINNED entry"
    );
}
