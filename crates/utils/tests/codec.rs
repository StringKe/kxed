use kxed_utils::codec::{
    decode_base64, decode_base64_flexible, decode_base64_url, decode_hex, decode_url_bytes,
    decode_url_component, encode_base64, encode_base64_url, encode_base64_url_padded, encode_hex,
    encode_hex_upper, encode_url_component, is_constant_time_eq, EncodingError,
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

#[cfg(feature = "compression")]
mod compression_cases {
    use kxed_utils::codec::{
        deflate_compress, gunzip_bounded, gzip_compress, inflate_bounded, zstd_compress,
        zstd_decompress_bounded, DecompressError,
    };

    #[test]
    fn gzip_deflate_and_zstd_round_trip_within_configured_byte_limits() {
        let payload = b"kxed bounded compression payload ".repeat(64);
        let limit = payload.len();

        let gz = gzip_compress(&payload).unwrap();
        assert_eq!(gunzip_bounded(&gz, limit).unwrap(), payload);

        let deflated = deflate_compress(&payload).unwrap();
        assert_eq!(inflate_bounded(&deflated, limit).unwrap(), payload);

        let zst = zstd_compress(&payload, 0).unwrap();
        assert_eq!(zstd_decompress_bounded(&zst, limit).unwrap(), payload);
    }

    #[test]
    fn bounded_decompressors_abort_early_on_compression_bombs() {
        let bomb_plain = vec![b'A'; 512 * 1024];
        let limit = 4_096;

        let gz = gzip_compress(&bomb_plain).unwrap();
        assert!(gz.len() < limit);
        assert!(matches!(
            gunzip_bounded(&gz, limit),
            Err(DecompressError::LimitExceeded { limit: 4_096 })
        ));

        let deflated = deflate_compress(&bomb_plain).unwrap();
        assert!(matches!(
            inflate_bounded(&deflated, limit),
            Err(DecompressError::LimitExceeded { limit: 4_096 })
        ));

        let zst = zstd_compress(&bomb_plain, 3).unwrap();
        assert!(zst.len() < limit);
        assert!(matches!(
            zstd_decompress_bounded(&zst, limit),
            Err(DecompressError::LimitExceeded { limit: 4_096 })
        ));
    }

    #[test]
    fn bounded_decompressors_enforce_exact_off_by_one_boundary() {
        let payload = vec![b'x'; 1_025];
        let gz = gzip_compress(&payload).unwrap();
        assert_eq!(gunzip_bounded(&gz, 1_025).unwrap().len(), 1_025);
        assert!(matches!(
            gunzip_bounded(&gz, 1_024),
            Err(DecompressError::LimitExceeded { limit: 1_024 })
        ));
    }
}
