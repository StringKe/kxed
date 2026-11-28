//! 只经公开 API 可达的二进制与 JSON wire：Event 帧、Presence 客户端帧与 topic 成员查询、Resident 调用帧、远端业务错误与 Livecell 浏览器消息；另有 `dispatch_envelope` 与 `node_stat` 的种子。

use bytes::Bytes;
use kxed_core::AppErr;
use kxed_livecell::{ClientMessage, DEFAULT_MAX_OPERATIONS, MAX_CLIENT_MESSAGE_BYTES};
use kxed_runtime::resident::{
    decode_bounded, encode_bounded, ResidentCallFrame, ResidentCallReply, ResidentReleaseFrame,
    ResidentReleaseReply, WIRE_MAX_PAYLOAD,
};
use serde::de::DeserializeOwned;
use serde::Serialize;
use std::collections::BTreeMap;
use std::fmt::Debug;

/// 解出的帧重编码后解回同一个值；postcard 的冗长 varint 让逐字节相等不成立。
pub fn event_frame(data: &[u8]) -> bool {
    let frame = Bytes::copy_from_slice(data);
    let Ok(decoded) = kxed_runtime::event::decode_event_frame(&frame) else {
        return false;
    };
    let encoded = kxed_runtime::event::encode_event_frame(decoded.name, &decoded.payload)
        .expect("a decoded frame fits the payload limit");
    assert_eq!(
        kxed_runtime::event::decode_event_frame(&encoded).expect("re-encoded frame decodes"),
        decoded
    );
    true
}

/// Event payload（含 durable 投递记录）与 `#[dispatch]` 参数、应答的 CBOR 解码。CBOR 接受不定长与非最短整数，所以断言第一次重编码即幂等；NaN 不等于自身，按重编码字节比较；带上尾随字节必须解码失败。
pub fn event_payload(data: &[u8]) -> bool {
    agrees_with_ciborium::<ciborium::Value>(data);
    agrees_with_ciborium::<(u64, String, Option<Vec<u8>>)>(data);
    agrees_with_ciborium::<BTreeMap<String, (i128, f64, bool)>>(data);
    agrees_with_ciborium::<Vec<(char, Vec<u8>, Option<()>)>>(data);
    let Some(value) = kxed_runtime::event::decode_payload::<ciborium::Value>(data) else {
        return false;
    };
    let mut expected = Vec::new();
    ciborium::ser::into_writer(&value, &mut expected).expect("a decoded value encodes");
    assert_eq!(
        kxed_runtime::event::payload_bytes(&value).ok().as_deref(),
        Some(&expected[..]),
        "encoder output differs from ciborium"
    );
    let trailing = [data, &[0]].concat();
    assert!(
        kxed_runtime::event::decode_payload::<ciborium::Value>(&trailing).is_none(),
        "trailing bytes are rejected"
    );
    let first = kxed_runtime::event::payload_bytes(&value).expect("a decoded payload re-encodes");
    let again = kxed_runtime::event::decode_payload::<ciborium::Value>(&first)
        .expect("re-encoded payload decodes");
    assert_eq!(
        kxed_runtime::event::payload_bytes(&again).ok(),
        Some(first),
        "payload encoding is not idempotent"
    );
    true
}

/// 载荷解码的结论只能由 ciborium 给出：自己的解码快路径与它在接受、拒绝与解出的值上必须一致。
fn agrees_with_ciborium<T: DeserializeOwned + Debug>(data: &[u8]) {
    let mut rest = data;
    let decoded: Option<T> = ciborium::de::from_reader(&mut rest).ok();
    let reference =
        decoded.filter(|_| rest.is_empty() && !kxed_core::__private::has_indefinite_bignum(data));
    assert_eq!(
        format!("{:?}", kxed_runtime::event::decode_payload::<T>(data)),
        format!("{reference:?}"),
        "decoder disagrees with ciborium"
    );
}

/// 冗长 varint 让逐字节相等不成立，只断言编码幂等；解出的帧带上尾随字节必须解码失败。
pub fn presence_client_frame(data: &[u8]) -> bool {
    let Ok(frame) = kxed_runtime::presence::ClientFrame::decode(data) else {
        return false;
    };
    let trailing = [data, &[0]].concat();
    assert!(
        kxed_runtime::presence::ClientFrame::decode(&trailing).is_err(),
        "trailing bytes are rejected"
    );
    let first = frame.encode().expect("a decoded frame re-encodes");
    let again =
        kxed_runtime::presence::ClientFrame::decode(&first).expect("re-encoded frame decodes");
    assert_eq!(again.encode().ok(), Some(first));
    true
}

fn resident_value<T: Serialize + DeserializeOwned + PartialEq + Debug>(wire: &[u8]) -> bool {
    let Ok(value) = decode_bounded::<T>(wire) else {
        return false;
    };
    let encoded = encode_bounded(&value, WIRE_MAX_PAYLOAD).expect("a decoded value re-encodes");
    assert_eq!(
        decode_bounded::<T>(&encoded).expect("re-encoded value decodes"),
        value
    );
    true
}

/// 首字节选类型：Resident 调用与释放的请求和应答。
pub fn resident_wire(data: &[u8]) -> bool {
    let Some((selector, wire)) = data.split_first() else {
        return false;
    };
    match selector % 4 {
        0 => resident_value::<ResidentCallFrame>(wire),
        1 => resident_value::<ResidentCallReply>(wire),
        2 => resident_value::<ResidentReleaseFrame>(wire),
        _ => resident_value::<ResidentReleaseReply>(wire),
    }
}

/// 远端 handler 的业务错误按业务载荷的 CBOR 随 reply 回到调用方，按 HTTP 错误重建。
/// CBOR 接受不定长与非最短整数，所以断言重编码幂等，不断言与输入逐字节相等。
pub fn app_err_wire(data: &[u8]) -> bool {
    let Some(error) = kxed_runtime::event::decode_payload::<AppErr>(data) else {
        return false;
    };
    let first = kxed_runtime::event::payload_bytes(&error).expect("a decoded error re-encodes");
    let again =
        kxed_runtime::event::decode_payload::<AppErr>(&first).expect("re-encoded error decodes");
    assert_eq!(again.status(), error.status());
    assert_eq!(again.code(), error.code());
    assert_eq!(
        (
            kxed_core::CallFailure::class(&again),
            kxed_core::CallFailure::may_have_executed(&again)
        ),
        (
            kxed_core::CallFailure::class(&error),
            kxed_core::CallFailure::may_have_executed(&error)
        )
    );
    assert_eq!(kxed_runtime::event::payload_bytes(&again).ok(), Some(first));
    true
}

/// 对端发来的 topic 成员查询与应答：解码过上限检查的值再编码后解回同一个值，应答只会被截短。
pub fn presence_topic_members(data: &[u8]) -> bool {
    kxed_runtime::presence::fuzz_topic_members_wire(data)
}

/// 浏览器消息：解码按原始字节限长，`validate` 按重编码限长，两者对同一条消息必须一致。
pub fn livecell_client_message(data: &[u8]) -> bool {
    let Ok(message) =
        ClientMessage::decode_with_limits(data, MAX_CLIENT_MESSAGE_BYTES, DEFAULT_MAX_OPERATIONS)
    else {
        return false;
    };
    message.validate().expect("a decoded message validates");
    let encoded = serde_json::to_vec(&message).expect("a decoded message re-encodes");
    assert_eq!(
        ClientMessage::decode(&encoded).expect("re-encoded message decodes"),
        message
    );
    true
}

pub(crate) fn seeds() -> Vec<(&'static str, Vec<u8>)> {
    let mut seeds = Vec::new();
    let order =
        kxed_runtime::event::payload_bytes(&serde_json::json!({ "id": 7 })).expect("seed payload");
    for (name, payload) in [("OrderCreated", Bytes::new()), ("orders.created", order)] {
        let frame =
            kxed_runtime::event::encode_event_frame(name, &payload).expect("seed event frame");
        seeds.push(("event_frame", frame.to_vec()));
    }
    let durable = serde_json::json!({ "order": 7, "amount": -12.5, "tags": ["a", null] });
    for payload in [
        kxed_runtime::event::payload_bytes(&durable).expect("seed payload"),
        kxed_runtime::event::payload_bytes(&(7u64, "EUR", u128::MAX)).expect("seed arguments"),
    ] {
        seeds.push(("event_payload", payload.to_vec()));
    }
    let bytes_frame = kxed_runtime::presence::ClientFrame::Bytes(Bytes::from_static(b"hello"));
    seeds.push((
        "presence_client_frame",
        bytes_frame.encode().expect("seed frame").to_vec(),
    ));
    let mut event = vec![0u8; 17];
    event.extend_from_slice(&[3, b'a', b'b', b'c']);
    seeds.push(("presence_client_frame", event));
    // postcard 写法：查询 `{topic: "lobby", limit: 5}`，应答 `{uids: ["alice", "bob"], truncated: false}`。
    seeds.push(("presence_topic_members", b"\x05lobby\x05".to_vec()));
    seeds.push((
        "presence_topic_members",
        b"\x02\x05alice\x03bob\x00".to_vec(),
    ));
    let id = kxed_runtime::resident::ResidentId::new("cart-7").expect("seed id");
    let call = ResidentCallFrame {
        kind: 3,
        id: id.clone(),
        call: Bytes::from_static(b"call"),
        reply_limit: 4096,
        hops: 0,
        budget_ms: 500,
    };
    let release =
        ResidentReleaseReply::new(kxed_runtime::resident::ResidentReleaseOutcome::Released, 9);
    for (selector, encoded) in [
        (0u8, postcard(&call)),
        (
            1,
            postcard(&ResidentCallReply::Business(Bytes::from_static(b"no"))),
        ),
        (2, postcard(&ResidentReleaseFrame { kind: 3, id })),
        (3, postcard(&release)),
    ] {
        let mut seed = vec![selector];
        seed.extend_from_slice(&encoded);
        seeds.push(("resident_wire", seed));
    }
    let error = AppErr::new(kxed::axum::http::StatusCode::CONFLICT, "order is locked")
        .with_code("order_locked")
        .with_detail("order", "42");
    let error = kxed_runtime::event::payload_bytes(&error).expect("seed error encodes");
    seeds.push(("app_err_wire", error.to_vec()));
    let quote = kxed_runtime::event::payload_bytes(&(7u64, "EUR")).expect("seed arguments");
    for (name, payload) in [("orders::quote", quote), ("ping", Bytes::new())] {
        let frame = kxed::__private::dispatch_request_bytes(0x2a, name, 1, payload)
            .expect("seed dispatch envelope");
        seeds.push(("dispatch_envelope", frame.to_vec()));
    }
    seeds.push((
        "livecell_client_message",
        br#"{"version":1,"connection":"c1","page":"p1","csrf":"t","revision":3,"event_id":"e1","kind":"event","target":"save","payload":{"id":7},"updates":[{"path":"form.name","value":"Ada"}],"calls":[{"method":"refresh","params":[1.5,null]}]}"#.to_vec(),
    ));
    let cluster = format!(
        r#"{{"collected_by":"aa","nodes":[{{"node":"aa","stat":{NODE_STAT},"error":null}},{{"node":"bb","stat":null,"error":"Timeout"}}]}}"#
    );
    seeds.push(("node_stat", NODE_STAT.as_bytes().to_vec()));
    seeds.push(("node_stat", cluster.into_bytes()));
    seeds
}

/// management `/stat` 的一份快照，带 Resident 段与一个 plugin 段落。
const NODE_STAT: &str = r#"{"node":"000000000000000000000000000000aa","process":{"pid":7,"app_version":"1.0.0","kxed_version":"0.0.1-alpha","build_generation":0,"uptime_secs":3,"environment":"production","capabilities":["public_connections"]},"http":{"in_flight":1,"responses_by_class":{"2xx":5}},"connections":{"in_flight":2,"limit":10},"presence":{"online_local":1,"online_cluster":1},"resident":{"instances":1,"instance_limit":4,"mailbox_depth":0,"mailbox_bytes":0,"placement":{"epoch":1,"candidates":1,"degraded":false,"quorum_agreeing_members":1,"quorum_size":1}},"fabric":{"cluster_id":"kxed","live_nodes":1},"task":{"queue_depth":4},"log":{"line_drop_total":null},"plugins":{"probe":{"ready":true}}}"#;

fn postcard<T: Serialize>(value: &T) -> Bytes {
    encode_bounded(value, WIRE_MAX_PAYLOAD).expect("seed encodes")
}
