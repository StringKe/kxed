//! `fuzz/` 的入口：对端发来的 Resident 业务载荷（消息、reply、业务错误）走生产的 CBOR 解码。
//! CBOR 接受不定长与非最短整数，同一个值有多种字节形式，所以不变式是「重编码后能解开且编码幂等」。

mod seeds;

use crate::resident::payload::{decode, encode};

pub use seeds::seeds;

/// NaN 不等于自身，所以按重编码字节比较；解出的载荷带上尾随字节必须被拒绝。
pub fn payload(wire: &[u8]) -> bool {
    let Ok(value) = decode::<ciborium::Value>(wire) else {
        return false;
    };
    let trailing = [wire, &[0]].concat();
    assert!(
        decode::<ciborium::Value>(&trailing).is_err(),
        "trailing bytes are rejected"
    );
    let first = encode(&value, usize::MAX).expect("a decoded payload re-encodes");
    let again = decode::<ciborium::Value>(&first).expect("re-encoded payload decodes");
    let second = encode(&again, usize::MAX).expect("a decoded payload re-encodes");
    assert_eq!(first, second, "payload encoding is not idempotent");
    true
}

#[cfg(test)]
mod tests {
    use super::payload;

    #[test]
    fn a_definite_bignum_is_stable_from_the_first_round() {
        assert!(payload(&[0xc3, 0x42, 0xb0, 0xff]));
    }

    #[test]
    fn indefinite_bignum_content_is_rejected_before_the_round_trip() {
        let mut high_bit = vec![0xc3, 0x5f, 0x50, 0x80];
        high_bit.extend([0; 15]);
        high_bit.push(0xff);
        assert!(!payload(&high_bit));
        assert!(!payload(&[0xc3, 0x5f, 0xff]));
        assert!(!payload(&[
            0xc3, 0x5f, 0x5f, 0x5f, 0x5f, 0x5f, 0x41, 0xb0, 0x41, 0xff, 0xff, 0xff, 0xff, 0xff,
            0xff
        ]));
    }
}
