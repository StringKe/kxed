//! `fuzz/` 的入口：对端发来的 Resident 业务载荷（消息、reply、业务错误）走生产的 CBOR 解码。
//! CBOR 接受不定长与非最短整数，同一个值有多种字节形式，所以不变式是「重编码后能解开且编码幂等」。

mod seeds;

use crate::payload::{decode, encode};

pub use seeds::seeds;

/// NaN 不等于自身，所以按重编码字节比较；解出的载荷带上尾随字节必须被拒绝。
/// 第一次重编码保留 bignum 标签，再解码时放得进整数的 bignum 变成整数，所以从第二次起比较。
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
    let canonical = reencode(&first);
    assert_eq!(
        canonical,
        reencode(&canonical),
        "payload encoding is not idempotent"
    );
    true
}

fn reencode(wire: &[u8]) -> Vec<u8> {
    let value = decode::<ciborium::Value>(wire).expect("re-encoded payload decodes");
    encode(&value, usize::MAX)
        .expect("a decoded payload re-encodes")
        .to_vec()
}

#[cfg(test)]
mod tests {
    use super::payload;

    #[test]
    fn a_small_bignum_settles_as_an_integer_after_one_round() {
        assert!(payload(&[0xc3, 0x42, 0xb0, 0xff]));
        assert!(payload(&[
            0xc3, 0x5f, 0x5f, 0x5f, 0x5f, 0x5f, 0x41, 0xb0, 0x41, 0xff, 0xff, 0xff, 0xff, 0xff,
            0xff
        ]));
    }
}
