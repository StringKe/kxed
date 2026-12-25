use kxed_utils::codec::{
    EncodingError, decode_base64, decode_base64_flexible, decode_base64_url, decode_hex,
    decode_url_bytes, decode_url_component, encode_base64, encode_base64_url,
    encode_base64_url_padded, encode_hex, encode_hex_upper, encode_url_component,
    is_constant_time_eq,
};
use proptest::prelude::*;

#[test]
fn base64_decoders_accept_unpadded_and_whitespace_tolerant_inputs() {
    let raw = b"\x00\xffhello+world/kxed";
    let standard = encode_base64(raw);
    let url = encode_base64_url(raw);
    let url_padded = encode_base64_url_padded(raw);

    assert_eq!(decode_base64(&standard).unwrap(), raw);
    assert_eq!(
        decode_base64(&format!("  {} \n\t ", standard.trim_end_matches('='))).unwrap(),
        raw
    );
    assert_eq!(decode_base64_url(&url).unwrap(), raw);
    assert_eq!(decode_base64_url(&url_padded).unwrap(), raw);
    assert_eq!(decode_base64_flexible(&standard).unwrap(), raw);
    assert_eq!(decode_base64_flexible(&url).unwrap(), raw);
    assert!(matches!(
        decode_base64("not!valid*base64"),
        Err(EncodingError::InvalidBase64(_))
    ));
}

#[test]
fn hex_and_url_percent_codecs_round_trip_and_reject_malformed_input() {
    let bytes = [0x00, 0xab, 0xcd, 0xef, 0x10];
    let lower = encode_hex(&bytes);
    let upper = encode_hex_upper(&bytes);
    assert_eq!(lower, "00abcdef10");
    assert_eq!(upper, "00ABCDEF10");
    assert_eq!(decode_hex(&format!("  {upper}\n")).unwrap(), bytes);
    assert!(matches!(
        decode_hex("abc"),
        Err(EncodingError::InvalidHex(_))
    ));

    let raw_text = "a/b?c=1&name=数据+分析~1.0";
    let encoded = encode_url_component(raw_text);
    assert!(!encoded.contains('/'));
    assert!(!encoded.contains('?'));
    assert!(encoded.contains('~'));
    assert_eq!(decode_url_component(&encoded).unwrap(), raw_text);
    assert_eq!(decode_url_bytes("%FF%00"), vec![0xff, 0x00]);
    assert!(matches!(
        decode_url_component("%FF%FE"),
        Err(EncodingError::InvalidUtf8(_))
    ));
}

#[test]
fn is_constant_time_eq_handles_equal_diff_and_length_mismatch() {
    assert!(is_constant_time_eq(b"", b""));
    assert!(is_constant_time_eq(
        b"kxed-secret-token",
        b"kxed-secret-token"
    ));
    assert!(!is_constant_time_eq(
        b"kxed-secret-token",
        b"kxed-secret-tokeN"
    ));
    assert!(!is_constant_time_eq(
        b"kxed-secret-token",
        b"Kxed-secret-token"
    ));
    assert!(!is_constant_time_eq(b"short", b"longer"));
    assert!(!is_constant_time_eq(b"", b"a"));
}

proptest! {
    #[test]
    fn base64_and_hex_round_trip_arbitrary_bytes(data in proptest::collection::vec(any::<u8>(), 0..512)) {
        prop_assert_eq!(decode_base64(&encode_base64(&data)).unwrap(), data.clone());
        prop_assert_eq!(decode_base64_url(&encode_base64_url(&data)).unwrap(), data.clone());
        prop_assert_eq!(decode_hex(&encode_hex(&data)).unwrap(), data);
    }
}
