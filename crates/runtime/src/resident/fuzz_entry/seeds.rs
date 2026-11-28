use crate::resident::payload::encode;
use serde::Serialize;

fn payload<T: Serialize>(value: &T) -> Vec<u8> {
    encode(value, usize::MAX)
        .expect("seed payload encodes")
        .to_vec()
}

/// 合法载荷样本：业务消息常见的 map、tuple 与字节串。
pub fn seeds() -> Vec<(&'static str, Vec<u8>)> {
    let mut message = std::collections::BTreeMap::new();
    message.insert("room", "lobby");
    message.insert("text", "hello");
    vec![
        ("resident_payload", payload(&message)),
        (
            "resident_payload",
            payload(&(String::from("cart-7"), 3_u32, Some(true))),
        ),
        (
            "resident_payload",
            payload(&bytes::Bytes::from_static(b"\x00\xff")),
        ),
    ]
}
