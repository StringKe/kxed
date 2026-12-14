use kxed_utils::id::{
    random_short_code, random_short_code_with, serde_base36, serde_base62, serde_crockford32,
    serde_obfuscated_base36, serde_obfuscated_base62, serde_opt_base36, serde_opt_base62,
    serde_opt_crockford32, serde_opt_obfuscated_base36, serde_opt_obfuscated_base62,
    serde_opt_sqid, serde_sqid, IdAlphabet, IdError, IdFormat, IdObfuscator, PrefixedId,
    PrefixedIdCodec, RadixCodec, ShortCodeGenerator, ShortCodeOptions, SnowflakeId, SqidCodec,
    SqidOptions, DEFAULT_OBFUSCATOR_BITS, DEFAULT_SHORT_CODE_LEN, MAX_OBFUSCATOR_BITS,
    MAX_SHORT_CODE_LEN, MIN_OBFUSCATOR_BITS, MIN_SHORT_CODE_LEN,
};
use proptest::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::str::FromStr;

#[test]
fn obfuscated_and_sqid_codecs_eliminate_plain_snowflake_prefix_and_round_trip() {
    let base_ts = 40_000_000_000_u64;
    let crockford_sqid = SqidCodec::crockford32();
    let mut plain_prefixes = HashSet::new();
    let (mut b36_firsts, mut b62_firsts, mut sqid_firsts, mut cf_firsts) = (
        HashSet::new(),
        HashSet::new(),
        HashSet::new(),
        HashSet::new(),
    );
    for i in 0_u64..64 {
        let id = SnowflakeId::from_parts(base_ts + i, 1, 0).unwrap();
        let plain = id.to_base36();
        plain_prefixes.insert(plain[..4].to_owned());
        assert_eq!(SnowflakeId::from_base36(&plain), Ok(id));
        let obf36 = id.to_obfuscated_base36();
        let obf62 = id.to_obfuscated_base62();
        let sqid = id.to_sqid().unwrap();
        let cf_sqid = crockford_sqid.encode_snowflake(id).unwrap();
        b36_firsts.insert(obf36.chars().next().unwrap());
        b62_firsts.insert(obf62.chars().next().unwrap());
        sqid_firsts.insert(sqid.chars().next().unwrap());
        cf_firsts.insert(cf_sqid.chars().next().unwrap());
        assert_eq!(SnowflakeId::from_obfuscated_base36(&obf36), Ok(id));
        assert_eq!(SnowflakeId::from_obfuscated_base62(&obf62), Ok(id));
        assert_eq!(SnowflakeId::from_sqid(&sqid), Ok(id));
        assert_eq!(crockford_sqid.decode_snowflake(&cf_sqid), Ok(id));
    }
    assert_eq!(plain_prefixes.len(), 1);
    assert!(b36_firsts.len() >= 8);
    assert!(b62_firsts.len() >= 8);
    assert!(sqid_firsts.len() >= 8);
    assert!(cf_firsts.len() >= 8);
}

#[test]
fn obfuscated_36_bit_seven_char_base36_short_links_are_unique_and_distributed() {
    let obf = IdObfuscator::from_key(b"short-link").with_bits(36).unwrap();
    assert_eq!(obf.bits(), 36);
    assert_eq!(obf.max_value(), (1_u64 << 36) - 1);
    let codec = RadixCodec::base36()
        .with_min_length(7)
        .unwrap()
        .with_obfuscator(obf);
    let mut codes = HashSet::new();
    let mut first_chars = HashSet::new();
    for v in 1_u64..=100 {
        let code = codec.encode_u64(v).unwrap();
        assert_eq!(code.len(), 7);
        assert!(codes.insert(code.clone()));
        first_chars.insert(code.chars().next().unwrap());
        assert_eq!(codec.decode_u64(&code), Ok(v));
    }
    assert_eq!(codes.len(), 100);
    assert!(first_chars.len() >= 15);
}

proptest! {
    #[test]
    fn all_id_formats_and_snowflake_helpers_round_trip_across_full_range(raw in 0_i64..=i64::MAX) {
        let id = SnowflakeId::from_i64(raw).unwrap();
        let formats = [
            IdFormat::PlainBase36,
            IdFormat::PlainBase62,
            IdFormat::PlainCrockford32,
            IdFormat::PlainBase58,
            IdFormat::ObfuscatedBase36,
            IdFormat::ObfuscatedBase62,
            IdFormat::ObfuscatedCrockford32,
            IdFormat::ObfuscatedBase58,
            IdFormat::Sqid,
        ];
        for format in formats {
            let encoded = format.encode_snowflake(id).unwrap();
            prop_assert_eq!(format.decode_snowflake(&encoded), Ok(id));
        }
        prop_assert_eq!(SnowflakeId::from_base36(&id.to_base36()), Ok(id));
        prop_assert_eq!(SnowflakeId::from_base62(&id.to_base62()), Ok(id));
        prop_assert_eq!(SnowflakeId::from_crockford32(&id.to_crockford32()), Ok(id));
        prop_assert_eq!(SnowflakeId::from_base58(&id.to_base58()), Ok(id));
        prop_assert_eq!(SnowflakeId::from_obfuscated_base36(&id.to_obfuscated_base36()), Ok(id));
        prop_assert_eq!(SnowflakeId::from_obfuscated_base62(&id.to_obfuscated_base62()), Ok(id));
        prop_assert_eq!(SnowflakeId::from_obfuscated_crockford32(&id.to_obfuscated_crockford32()), Ok(id));
        prop_assert_eq!(SnowflakeId::from_obfuscated_base58(&id.to_obfuscated_base58()), Ok(id));
        let sqid = id.to_sqid().unwrap();
        prop_assert_eq!(SnowflakeId::from_sqid(&sqid), Ok(id));
        let prefixed = id.to_prefixed("ord").unwrap();
        prop_assert_eq!(SnowflakeId::from_prefixed(&prefixed, "ord"), Ok(id));
    }

    #[test]
    fn obfuscator_bijection_round_trips_for_all_supported_bit_widths(
        bits in MIN_OBFUSCATOR_BITS..=MAX_OBFUSCATOR_BITS,
        raw in any::<u64>(),
    ) {
        let obf = IdObfuscator::from_key(b"prop-key").with_bits(bits).unwrap();
        let value = raw & obf.max_value();
        let scrambled = obf.obfuscate_u64(value).unwrap();
        prop_assert!(scrambled <= obf.max_value());
        prop_assert_eq!(obf.deobfuscate_u64(scrambled), Ok(value));
    }
}

#[test]
fn obfuscator_enforces_bit_widths_ranges_keys_and_namespaces() {
    assert_eq!(MIN_OBFUSCATOR_BITS, 2);
    assert_eq!(DEFAULT_OBFUSCATOR_BITS, 63);
    assert_eq!(MAX_OBFUSCATOR_BITS, 64);
    assert_eq!(IdObfuscator::new().bits(), 63);
    for bad in [0, 1, 65] {
        assert!(matches!(
            IdObfuscator::new().with_bits(bad),
            Err(IdError::InvalidBitWidth { .. })
        ));
    }
    let small = IdObfuscator::from_seed(7).with_bits(8).unwrap();
    assert!(matches!(
        small.obfuscate_u64(256),
        Err(IdError::ValueOutOfRange { .. })
    ));
    assert!(matches!(
        small.deobfuscate_u64(256),
        Err(IdError::ValueOutOfRange { .. })
    ));
    let id = SnowflakeId::from_parts(10_000, 3, 9).unwrap();
    let obf62 = IdObfuscator::new().with_bits(62).unwrap();
    assert!(matches!(
        obf62.obfuscate_snowflake(id),
        Err(IdError::InvalidBitWidth { .. })
    ));
    let obf64 = IdObfuscator::from_key(b"k64").with_bits(64).unwrap();
    assert_eq!(obf64.max_value(), u64::MAX);
    let enc64 = obf64.obfuscate_snowflake(id).unwrap();
    assert_eq!(obf64.deobfuscate_snowflake(enc64), Ok(id));
    let k1 = IdObfuscator::from_key(b"alpha");
    let k2 = IdObfuscator::from_key(b"beta");
    let ns1 = k1.clone().with_namespace("users");
    let ns2 = k1.clone().with_namespace("orders");
    assert!((0_u64..16).any(|v| k1.obfuscate_u64(v) != k2.obfuscate_u64(v)));
    assert!((0_u64..16).any(|v| ns1.obfuscate_u64(v) != ns2.obfuscate_u64(v)));
    assert!(
        (0_u64..16).any(|v| IdObfuscator::from_seed(1).obfuscate_u64(v)
            != IdObfuscator::from_seed(2).obfuscate_u64(v))
    );
}

#[test]
fn radix_codecs_handle_case_crockford_aliases_overflow_and_invalid_inputs() {
    let cf = RadixCodec::crockford32();
    let b36 = RadixCodec::base36();
    let b62 = RadixCodec::base62();
    let b58 = RadixCodec::base58();
    let no_look = RadixCodec::no_lookalike();
    let mixed = RadixCodec::no_lookalike_mixed();
    assert_eq!(cf.decode_u64("1i-lO"), cf.decode_u64("1110"));
    assert_eq!(cf.decode_u64("0o-I"), cf.decode_u64("001"));
    assert_eq!(b36.decode_u64("AbCd"), b36.decode_u64("abcd"));
    assert_eq!(no_look.decode_u64("ABCD"), no_look.decode_u64("abcd"));
    assert_ne!(b62.decode_u64("aB"), b62.decode_u64("Ab"));
    assert_ne!(b58.decode_u64("aB"), b58.decode_u64("Ab"));
    let mv = mixed.encode_u64(987_654).unwrap();
    assert_eq!(mixed.decode_u64(&mv), Ok(987_654));
    for empty_or_hyphen in ["", "-", "---"] {
        assert!(matches!(
            cf.decode_u64(empty_or_hyphen),
            Err(IdError::InvalidEncoding(_))
        ));
    }
    let too_long = "1".repeat(129);
    for bad in ["", "!"] {
        assert!(matches!(
            b36.decode_u64(bad),
            Err(IdError::InvalidEncoding(_))
        ));
    }
    assert!(matches!(
        b36.decode_u64(&too_long),
        Err(IdError::InvalidLength { .. })
    ));
    assert!(matches!(
        b58.decode_u64("0OIl"),
        Err(IdError::InvalidEncoding(_))
    ));
    assert!(matches!(
        no_look.decode_u64("01ilo"),
        Err(IdError::InvalidEncoding(_))
    ));
    assert!(matches!(
        b36.decode_u64("zzzzzzzzzzzzzz"),
        Err(IdError::InvalidEncoding(_))
    ));
    assert!(matches!(
        b62.decode_u64("zzzzzzzzzzzz"),
        Err(IdError::InvalidEncoding(_))
    ));
    let sign_bit_over = b36.encode_u64(1_u64 << 63).unwrap();
    assert!(b36.decode_snowflake(&sign_bit_over).is_err());
    assert!(matches!(
        RadixCodec::new(IdAlphabet::Custom("aba".into())),
        Err(IdError::InvalidAlphabet(_))
    ));
    assert!(matches!(
        RadixCodec::base36().with_min_length(129),
        Err(IdError::InvalidLength { .. })
    ));
    let plain = b36
        .clone()
        .with_obfuscator(IdObfuscator::new())
        .without_obfuscator();
    assert_eq!(plain.encode_u64(42), Ok("16".to_owned()));
}

#[test]
fn sqid_codec_supports_multi_numbers_keyed_alphabets_blocklist_and_canonical_check() {
    let plain = SqidOptions::new().without_obfuscator().build().unwrap();
    assert!(matches!(
        plain.encode_many(&[]),
        Err(IdError::SqidFailed(_))
    ));
    for nums in [&[0_u64][..], &[1, 2, 3], &[u64::MAX, 0, 42]] {
        let encoded = plain.encode_many(nums).unwrap();
        assert_eq!(plain.decode_many(&encoded), Ok(nums.to_vec()));
    }
    let id = SnowflakeId::from_parts(123_456, 9, 77).unwrap();
    let plain_sf = plain.encode_snowflake(id).unwrap();
    assert_eq!(plain.decode_u64(&plain_sf), Ok(id.as_u64()));
    assert_eq!(plain.decode_snowflake(&plain_sf), Ok(id));
    let plain_b36 = SqidOptions::base36().without_obfuscator().build().unwrap();
    let base_token = plain_b36.encode_u64(123_456).unwrap();
    assert!(base_token.len() >= 3);
    let blocked_b36 = SqidOptions::base36()
        .without_obfuscator()
        .with_extra_blocklist([base_token.clone()])
        .build()
        .unwrap();
    let rerolled = blocked_b36.encode_u64(123_456).unwrap();
    assert_ne!(rerolled, base_token);
    assert_eq!(blocked_b36.decode_u64(&rerolled), Ok(123_456));
    let k1 = SqidOptions::base36()
        .with_keyed_alphabet("0123456789abcdefghijklmnopqrstuvwxyz", b"key-one")
        .with_min_length(10)
        .with_extra_blocklist(["abcd", "wxyz"])
        .build()
        .unwrap();
    let k2 = SqidOptions::new()
        .with_keyed_alphabet("0123456789abcdefghijklmnopqrstuvwxyz", b"key-two")
        .with_blocklist(["badword"])
        .build()
        .unwrap();
    let s1 = k1.encode_many(&[11, 22, 33]).unwrap();
    let s2 = k2.encode_many(&[11, 22, 33]).unwrap();
    assert!(s1.len() >= 10);
    assert_ne!(s1, s2);
    assert!(!s1.contains("abcd") && !s1.contains("wxyz"));
    assert_eq!(k1.decode_many(&s1), Ok(vec![11, 22, 33]));
    assert_eq!(k2.decode_many(&s2), Ok(vec![11, 22, 33]));
    let multi = plain.encode_many(&[100, 200, 300]).unwrap();
    let alt = if multi.starts_with('a') { 'b' } else { 'a' };
    let non_canonical = format!("{alt}{}", &multi[1..]);
    assert!(matches!(
        plain.decode_many(&non_canonical),
        Err(IdError::InvalidEncoding(_))
    ));
    assert!(matches!(
        SqidCodec::no_lookalike().decode_u64(""),
        Err(IdError::InvalidEncoding(_))
    ));
    assert!(matches!(
        SqidOptions::new().with_alphabet("ab").build(),
        Err(IdError::InvalidAlphabet(_))
    ));
}

#[test]
fn short_code_generator_enforces_lengths_alphabets_exclusions_and_prefixes() {
    assert_eq!(MIN_SHORT_CODE_LEN, 6);
    assert_eq!(DEFAULT_SHORT_CODE_LEN, 8);
    assert_eq!(MAX_SHORT_CODE_LEN, 32);
    let default_gen = ShortCodeGenerator::default();
    assert_eq!(default_gen.length(), 8);
    assert_eq!(default_gen.min_length(), 6);
    assert_eq!(default_gen.max_length(), 32);
    assert_eq!(default_gen.prefix(), None);
    for bad in [0, 5, 33, 64] {
        assert!(matches!(
            random_short_code(bad),
            Err(IdError::InvalidLength { .. })
        ));
        assert!(matches!(
            default_gen.generate_with_length(bad),
            Err(IdError::InvalidLength { .. })
        ));
    }
    assert_eq!(default_gen.generate_with_length(6).unwrap().len(), 6);
    assert_eq!(default_gen.generate_with_length(32).unwrap().len(), 32);
    let mut seen = HashSet::new();
    let mut first_chars = HashSet::new();
    for _ in 0..200 {
        let code = default_gen.generate().unwrap();
        assert_eq!(code.len(), 8);
        assert!(!code.chars().any(|c| "01iIlLoO".contains(c)));
        assert!(code.chars().any(|c| c.is_ascii_alphabetic()));
        assert!(code.chars().any(|c| c.is_ascii_digit()));
        assert!(default_gen.validate(&code).is_ok());
        assert!(default_gen.is_valid(&code));
        first_chars.insert(code.chars().next().unwrap());
        assert!(seen.insert(code));
    }
    assert_eq!(seen.len(), 200);
    assert!(first_chars.len() >= 15);
    assert!(!default_gen.is_valid("abcdefgh"));
    assert!(!default_gen.is_valid("23456789"));
    assert!(!default_gen.is_valid("abcd01il"));
    assert!(!default_gen.is_valid("abc23"));
}

#[test]
fn short_code_options_cover_mixed_leading_letter_prefix_and_custom_ranges() {
    assert!(matches!(
        ShortCodeOptions::new(10).with_max_length(33).build(),
        Err(IdError::InvalidLength { .. })
    ));
    assert!(matches!(
        ShortCodeOptions::new(7).with_min_length(8).build(),
        Err(IdError::InvalidLength { .. })
    ));
    let ranged = ShortCodeOptions::no_lookalike_mixed(10)
        .with_min_length(8)
        .with_max_length(16)
        .with_excluded_chars("23ab")
        .with_leading_letter()
        .with_prefix("inv")
        .build()
        .unwrap();
    assert_eq!(ranged.prefix(), Some("inv"));
    for _ in 0..20 {
        let code = ranged.generate().unwrap();
        let body = code.strip_prefix("inv_").unwrap();
        assert!((8..=16).contains(&body.len()));
        assert!(body.chars().next().unwrap().is_ascii_alphabetic());
        assert!(!body.chars().any(|c| "01IOilo23ab".contains(c)));
        assert!(ranged.validate(&code).is_ok());
    }
    assert!(!ranged.is_valid("inv_456789ab"));
    assert!(!ranged.is_valid("usr_abcdefgh"));
    assert!(!ranged.is_valid("inv_23ab4567"));
    assert!(matches!(
        ShortCodeOptions::base36(8).with_prefix("Bad").build(),
        Err(IdError::InvalidPrefix(_))
    ));
    assert!(matches!(
        ShortCodeOptions::base62(8)
            .with_alphabet(IdAlphabet::Custom("23456789".into()))
            .build(),
        Err(IdError::InvalidAlphabet(_))
    ));
    let digits_only = ShortCodeOptions::crockford32(8)
        .with_alphabet(IdAlphabet::Custom("23456789".into()))
        .without_require_letter_and_digit()
        .without_leading_letter();
    let code = random_short_code_with(&digits_only).unwrap();
    assert_eq!(code.len(), 8);
    assert!(code.chars().all(|c| "23456789".contains(c)));
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
struct CodecPayload {
    #[serde(with = "serde_base36")]
    b36: SnowflakeId,
    #[serde(with = "serde_base62")]
    b62: i64,
    #[serde(with = "serde_crockford32")]
    cf32: SnowflakeId,
    #[serde(with = "serde_obfuscated_base36")]
    obf36: SnowflakeId,
    #[serde(with = "serde_obfuscated_base62")]
    obf62: i64,
    #[serde(with = "serde_sqid")]
    sqid: SnowflakeId,
    #[serde(default, with = "serde_opt_base36")]
    opt_b36: Option<SnowflakeId>,
    #[serde(default, with = "serde_opt_base62")]
    opt_b62: Option<i64>,
    #[serde(default, with = "serde_opt_crockford32")]
    opt_cf32: Option<SnowflakeId>,
    #[serde(default, with = "serde_opt_obfuscated_base36")]
    opt_obf36: Option<SnowflakeId>,
    #[serde(default, with = "serde_opt_obfuscated_base62")]
    opt_obf62: Option<i64>,
    #[serde(default, with = "serde_opt_sqid")]
    opt_sqid: Option<SnowflakeId>,
}

#[derive(Debug, Serialize, Deserialize)]
struct NegativeGuard {
    #[serde(with = "serde_obfuscated_base36")]
    raw: i64,
}

#[test]
fn serde_codec_modules_and_prefixed_ids_round_trip_and_reject_invalid_values() {
    let id = SnowflakeId::from_parts(5_000_000, 12, 34).unwrap();
    let full = CodecPayload {
        b36: id,
        b62: id.as_i64(),
        cf32: id,
        obf36: id,
        obf62: id.as_i64(),
        sqid: id,
        opt_b36: Some(id),
        opt_b62: Some(id.as_i64()),
        opt_cf32: None,
        opt_obf36: Some(id),
        opt_obf62: None,
        opt_sqid: Some(id),
    };
    let json = serde_json::to_string(&full).unwrap();
    assert!(json.contains(r#""opt_cf32":null"#));
    assert!(json.contains(r#""opt_obf62":null"#));
    let decoded: CodecPayload = serde_json::from_str(&json).unwrap();
    assert_eq!(decoded, full);
    assert!(serde_json::to_string(&NegativeGuard { raw: -1 }).is_err());
    assert!(serde_json::from_str::<NegativeGuard>(r#"{"raw":"-1"}"#).is_err());
    let prefixed = PrefixedId::new("usr", id).unwrap();
    assert_eq!(prefixed.prefix(), "usr");
    assert_eq!(prefixed.id(), id);
    let json_prefixed = serde_json::to_string(&prefixed).unwrap();
    assert_eq!(
        serde_json::from_str::<PrefixedId>(&json_prefixed).unwrap(),
        prefixed
    );
    let displayed = prefixed.to_string();
    assert_eq!(displayed, prefixed.as_str());
    assert_eq!(PrefixedId::from_str(&displayed), Ok(prefixed.clone()));
    assert!(matches!(
        PrefixedId::parse(prefixed.as_str(), "ord", IdFormat::ObfuscatedBase36),
        Err(IdError::PrefixMismatch { .. })
    ));
    let sqid_pref = PrefixedId::with_format("ord", id, IdFormat::Sqid).unwrap();
    assert_eq!(
        PrefixedId::parse_any(sqid_pref.as_str(), IdFormat::Sqid),
        Ok(sqid_pref)
    );
    let codec = PrefixedIdCodec::new("tok").unwrap();
    assert_eq!(codec.prefix(), "tok");
    let tok = codec.encode(id).unwrap();
    assert_eq!(codec.decode(&tok), Ok(id));
    assert!(matches!(
        codec.decode(prefixed.as_str()),
        Err(IdError::PrefixMismatch { .. })
    ));
    let sq_codec = PrefixedIdCodec::with_sqid("key", SqidCodec::default()).unwrap();
    let sq_u64 = sq_codec.encode_u64(42).unwrap();
    assert_eq!(sq_codec.decode_u64(&sq_u64), Ok(42));
    let rx_codec = PrefixedIdCodec::with_radix("lnk", RadixCodec::base36()).unwrap();
    let lnk = rx_codec.encode_u64(99).unwrap();
    assert_eq!(rx_codec.decode_u64(&lnk), Ok(99));
}
