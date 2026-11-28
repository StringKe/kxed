use super::*;

fn cbor_len<T: Serialize>(value: &T) -> usize {
    let mut bytes = Vec::new();
    ciborium::ser::into_writer(value, &mut bytes).expect("cbor encodes");
    bytes.len()
}

fn assert_exact<T: WireExact + Serialize>(value: T) {
    assert_eq!(
        value.wire_len(),
        cbor_len(&value),
        "{}",
        std::any::type_name::<T>()
    );
}

/// 快速路径的帧上限判定全靠这个长度：每种类型都要与 CBOR 的实际编码逐字节一致。
#[test]
fn wire_len_matches_cbor_for_every_exact_type() {
    assert_exact(());
    assert_exact(true);
    for value in [
        0_u64,
        23,
        24,
        255,
        256,
        65_535,
        65_536,
        u64::from(u32::MAX),
        u64::from(u32::MAX) + 1,
        u64::MAX,
    ] {
        assert_exact(value);
        assert_exact(value as u32);
        assert_exact(value as u16);
        assert_exact(value as u8);
        assert_exact(value as usize);
    }
    for value in [
        0_i64,
        -1,
        23,
        -24,
        24,
        -25,
        -256,
        -257,
        65_536,
        -65_537,
        i64::MIN,
        i64::MAX,
    ] {
        assert_exact(value);
        assert_exact(value as i32);
        assert_exact(value as i16);
        assert_exact(value as i8);
        assert_exact(value as isize);
    }
    for value in ['a', 'é', '中', '\u{1F980}'] {
        assert_exact(value);
    }
    for len in [0, 23, 24, 255, 256, 70_000] {
        assert_exact("x".repeat(len));
        assert_exact(Bytes::from(vec![9; len]));
    }
    assert_exact(vec![1_u32, 300, 70_000]);
    assert_exact(vec![0_u8; 30]);
    assert_exact(Some("hello".to_owned()));
    assert_exact(None::<u64>);
    assert_exact(vec![(), ()]);
    assert_exact((1_u8, "two".to_owned(), -3_i64, Some(4_u16), vec![5_u8], 'x'));
}

#[test]
fn the_ok_reply_overhead_matches_the_encoded_reply() {
    for value in [0_u64, 24, u64::MAX] {
        let reply = DispatchReply::<u64, ()>::Ok(value);
        assert_eq!(cbor_len(&reply), REPLY_OK_OVERHEAD + value.wire_len());
    }
}
