//! Task、Event、Resident 的 CBOR 业务载荷在交给 ciborium 之前共用的拒绝规则。含 tag 的载荷一定走这条回落路径。

use ciborium_ll::{Decoder, Header};

/// ciborium 把内容不定长的 bignum（tag 2/3）按 `deserialize_any` 读成 `Tag`，重编码为定长后再读却成了整数，16 字节且最高位为 1 的负数第二次还解不开，往返一次值就变；kxed 的编码器只写定长，所以整份载荷拒绝。
#[doc(hidden)]
pub fn has_indefinite_bignum(bytes: &[u8]) -> bool {
    let tag_then_indefinite = |pair: &[u8]| matches!(pair, [0x02 | 0x03 | 0xc2 | 0xc3, 0x5f]);
    if !bytes.windows(2).any(tag_then_indefinite) {
        return false;
    }
    let mut rest = bytes;
    let mut after_bignum_tag = false;
    while !rest.is_empty() {
        let mut decoder = Decoder::from(rest);
        let Ok(header) = decoder.pull() else {
            return false;
        };
        let content = match header {
            Header::Bytes(None) if after_bignum_tag => return true,
            Header::Bytes(Some(length)) | Header::Text(Some(length)) => length,
            _ => 0,
        };
        after_bignum_tag = matches!(header, Header::Tag(2 | 3));
        let next = decoder.offset().checked_add(content);
        let Some(remaining) = next.and_then(|end| rest.get(end..)) else {
            return false;
        };
        rest = remaining;
    }
    false
}

/// 回落给 ciborium 前拒绝截断的超大定长容器头：每个数组元素至少 1 字节、每对 map 键值至少 2 字节，超出剩余字节数的声明必然解码失败，提前拦截避免 ciborium 把伪造的 `size_hint` 传给 Visitor 引发预分配放大。
pub(super) fn has_impossible_container(bytes: &[u8]) -> bool {
    let mut rest = bytes;
    while !rest.is_empty() {
        let mut decoder = Decoder::from(rest);
        let Ok(header) = decoder.pull() else {
            return true;
        };
        let Some(after_head) = rest.get(decoder.offset()..) else {
            return true;
        };
        let skip = match header {
            Header::Bytes(Some(length)) | Header::Text(Some(length)) => {
                if length > after_head.len() {
                    return true;
                }
                length
            }
            Header::Array(Some(length)) => {
                if length > after_head.len() {
                    return true;
                }
                0
            }
            Header::Map(Some(length)) => {
                if length > after_head.len() / 2 {
                    return true;
                }
                0
            }
            _ => 0,
        };
        rest = &after_head[skip..];
    }
    false
}

#[cfg(test)]
mod tests {
    use super::has_indefinite_bignum;

    #[test]
    fn indefinite_bignum_content_is_found_behind_any_tag_form() {
        let mut high_bit = vec![0xc3, 0x5f, 0x50, 0x80];
        high_bit.extend([0; 15]);
        high_bit.push(0xff);
        for wire in [
            &[0xc3, 0x5f, 0xff][..],
            &[0xd8, 0x03, 0x5f, 0xff],
            &[0xc7, 0xc2, 0x5f, 0x41, 0x01, 0xff],
            &[0x82, 0x01, 0xc2, 0x5f, 0xff],
            &high_bit,
        ] {
            assert!(has_indefinite_bignum(wire), "{wire:02x?}");
        }
    }

    #[test]
    fn definite_bignums_and_lookalike_content_pass() {
        for wire in [
            &[0xc3, 0x40][..],
            &[0xc2, 0x42, 0x00, 0x07],
            &[0x42, 0x02, 0x5f],
            &[0x82, 0x02, 0x5f, 0x41, 0x09, 0xff],
            &[0x63, 0x61, 0xc3, 0x5f],
        ] {
            assert!(!has_indefinite_bignum(wire), "{wire:02x?}");
        }
    }
}
