use super::*;

fn postcard_len<T: Serialize>(value: &T) -> usize {
    postcard::to_stdvec(value).expect("postcard encodes").len()
}

fn assert_exact<T: WireExact + Serialize>(value: T) {
    assert_eq!(
        value.wire_len(),
        postcard_len(&value),
        "{}",
        std::any::type_name::<T>()
    );
}

/// 快速路径的帧上限判定全靠这个长度：每种类型都要与 postcard 的实际编码逐字节一致。
#[test]
fn wire_len_matches_postcard_for_every_exact_type() {
    assert_exact(());
    assert_exact(true);
    for value in [0_u64, 127, 128, 16_383, 16_384, u64::MAX] {
        assert_exact(value);
        assert_exact(value as u32);
        assert_exact(value as u16);
        assert_exact(u128::from(value) << 60);
        assert_exact(value as usize);
    }
    for value in [0_i64, -1, 63, -64, 64, -65, i64::MIN, i64::MAX] {
        assert_exact(value);
        assert_exact(value as i32);
        assert_exact(value as i16);
        assert_exact(i128::from(value) * 1_000_000);
        assert_exact(value as i8);
    }
    assert_exact(7_u8);
    assert_exact(1.5_f32);
    assert_exact(2.5_f64);
    for value in ['a', 'é', '中', '\u{1F980}'] {
        assert_exact(value);
    }
    assert_exact("x".repeat(200));
    assert_exact(Bytes::from(vec![9; 300]));
    assert_exact(vec![1_u32, 300, 70_000]);
    assert_exact(Some("hello".to_owned()));
    assert_exact(None::<u64>);
    assert_exact((1_u8, "two".to_owned(), 3_i64, Some(4_u16), vec![5_u8], 'x'));
}
