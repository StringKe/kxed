//! `fuzz/` 的入口：每个函数接收不可信字节，走生产解码路径，违反不变式时 panic 交给 libFuzzer 记录。
//! 只在 `fuzz` feature 下编译；gate 的 all-features clippy 与测试构建也会编译它。

mod gossip;
mod record;

use crate::fabric::auth::{FabricKey, FabricKeyring, HandshakeRole};
use crate::fabric::codec::{decode_rest, encode, encode_wire, MAX_FRAME_REST, WIRE_SEGMENTS};
use crate::fabric::session::{
    decode_hello, encode_hello, negotiate, preamble, respond_to, MAX_HANDSHAKE_MESSAGE,
    PREAMBLE_LEN,
};
use bytes::Bytes;
use std::sync::OnceLock;

pub use gossip::{gossip, gossip_values};
pub use record::record;

fn loopback_key() -> &'static FabricKey {
    static KEY: OnceLock<FabricKey> = OnceLock::new();
    KEY.get_or_init(FabricKey::loopback)
}

/// 长度前缀之后的帧体：解出的帧重编码后仍能解开，且连续编码与分段零拷贝编码逐字节一致。
/// 本模块的入口都返回输入是否走到了解码成功的路径，种子测试据此确认每个 target 有合法样本。
pub fn frame(data: &[u8]) -> bool {
    let Ok(frame) = decode_rest(Bytes::copy_from_slice(data)) else {
        return false;
    };
    let encoded = encode(&frame);
    let rest = encoded.slice(4..);
    assert!(rest.len() <= MAX_FRAME_REST);
    assert_eq!(encoded[..4], (rest.len() as u32).to_le_bytes());
    let wire = encode_wire(frame);
    let mut segmented = Vec::with_capacity(wire.len());
    for index in 0..WIRE_SEGMENTS {
        segmented.extend_from_slice(wire.segment(index));
    }
    assert_eq!(
        segmented, encoded,
        "segmented and contiguous encodings differ"
    );
    let again = decode_rest(rest).expect("a re-encoded frame decodes");
    assert_eq!(encode(&again), encoded);
    true
}

/// 对端 preamble 加 msg1，按 responder 处理；msg1 截到 `recv_message` 接受的上限。
pub fn handshake(data: &[u8]) -> bool {
    let Some((remote, message)) = data.split_first_chunk::<PREAMBLE_LEN>() else {
        return false;
    };
    let message = &message[..message.len().min(MAX_HANDSHAKE_MESSAGE)];
    let keys = FabricKeyring::single(loopback_key().clone());
    let Ok(mut state) = respond_to(*remote, &keys, message) else {
        return false;
    };
    let mut reply = [0u8; MAX_HANDSHAKE_MESSAGE];
    state
        .write_message(&[], &mut reply)
        .expect("an accepted msg1 is answered");
    assert!(
        state.is_handshake_finished(),
        "the handshake completes after msg2"
    );
    true
}

/// Hello 的每个字段都按位校验，所以合法 Hello 只有一种字节形式。
pub fn hello(data: &[u8]) -> bool {
    let Ok((peer, shapes)) = decode_hello(data) else {
        return false;
    };
    assert_eq!(
        encode_hello(peer, &shapes),
        data,
        "Hello re-encodes to other bytes"
    );
    true
}

/// 每个 target 的合法样本，`fuzz/tests/seeds.rs` 校验后写入初始语料。
pub fn seeds() -> Vec<(&'static str, Vec<u8>)> {
    let mut seeds = frame_seeds();
    seeds.push(("fabric_handshake", handshake_seed()));
    seeds.push(("fabric_hello", hello_seed()));
    seeds.extend(record::seeds());
    seeds.extend(gossip::seeds());
    seeds
}

fn frame_seeds() -> Vec<(&'static str, Vec<u8>)> {
    use crate::fabric::codec::Frame;
    use crate::fabric::types::{Dest, Envelope, EnvelopeParts, NodeId, ReplyParts, TopicId};
    let tell = Envelope {
        id: 7,
        corr: 0,
        kind: crate::fabric::KIND_EVENT,
        dest: Dest::Topic(TopicId(Bytes::from_static(b"orders"))),
        payload: Bytes::from_static(b"payload"),
        want_ack: true,
        source: None,
        source_generation: None,
        route_applied: false,
        trace: None,
    };
    let ask = Envelope {
        id: 9,
        corr: 11,
        dest: Dest::Node(NodeId(3)),
        want_ack: false,
        trace: Some([7; crate::fabric::TRACE_LEN]),
        ..tell.clone()
    };
    let frames = [
        Frame::Tell(EnvelopeParts::plain(tell).expect("seed tell")),
        Frame::Ask(EnvelopeParts::plain(ask).expect("seed ask")),
        Frame::Reply {
            corr: 11,
            ok: true,
            parts: ReplyParts::plain(Bytes::from_static(b"reply")).expect("seed reply"),
        },
        Frame::Credit(32),
        Frame::CancelAsk { corr: 11 },
        Frame::Departing,
    ];
    frames
        .iter()
        .map(|frame| ("fabric_frame", encode(frame)[4..].to_vec()))
        .collect()
}

fn handshake_seed() -> Vec<u8> {
    let mut initiator = negotiate(preamble(), loopback_key(), HandshakeRole::Initiator)
        .expect("the local preamble is accepted");
    let mut message = [0u8; MAX_HANDSHAKE_MESSAGE];
    let len = initiator
        .write_message(&[], &mut message)
        .expect("msg1 is written");
    let mut seed = preamble().to_vec();
    seed.extend_from_slice(&message[..len]);
    seed
}

fn hello_seed() -> Vec<u8> {
    use crate::fabric::session::PeerHello;
    use crate::fabric::types::{NodeId, ProcessCapabilities};
    use crate::fabric::wire_shape::{FabricWireShape, WireShapes};
    let hello = PeerHello {
        node: NodeId(0x0123_4567_89ab_cdef),
        generation: 42,
        capabilities: ProcessCapabilities::ALL,
        task_gates: crate::fabric::TaskAdmissionGates::OPEN,
    };
    let shapes = WireShapes::from_ascending(vec![
        FabricWireShape { id: 1, shape: 10 },
        FabricWireShape { id: 2, shape: 20 },
    ]);
    encode_hello(hello, &shapes)
}

#[cfg(test)]
mod property_tests {
    use super::*;
    use proptest::prelude::*;

    proptest! {
        #[test]
        fn proptest_fabric_wire_decoders_never_panic_on_arbitrary_bytes(
            data in prop::collection::vec(any::<u8>(), 0..512),
        ) {
            let _ = frame(&data);
            let _ = handshake(&data);
            let _ = hello(&data);
            let _ = record(&data);
            let _ = gossip(&data);
            let _ = gossip_values(&data);
        }
    }
}
