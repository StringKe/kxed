//! URL 友好 ID 编解码、前缀 ID、Sqids 与短码校验入口：所有接受解码的输入必须满足无损往返或校验一致性。

use kxed::id::{IdError, PrefixedId, ShortCodeGenerator, SnowflakeId, SqidCodec};
use std::str::FromStr;

type SnowflakeCodec = (
    fn(&str) -> Result<SnowflakeId, IdError>,
    fn(SnowflakeId) -> String,
);

/// 将字节解释为 UTF-8，依次经各 ID 编解码器与短码校验器，断言解出值可无损往返。
pub fn id_codec(data: &[u8]) -> bool {
    let Ok(text) = std::str::from_utf8(data) else {
        return false;
    };
    let mut accepted = false;
    let codecs: [SnowflakeCodec; 8] = [
        (SnowflakeId::from_base36, SnowflakeId::to_base36),
        (SnowflakeId::from_base62, SnowflakeId::to_base62),
        (SnowflakeId::from_crockford32, SnowflakeId::to_crockford32),
        (SnowflakeId::from_base58, SnowflakeId::to_base58),
        (
            SnowflakeId::from_obfuscated_base36,
            SnowflakeId::to_obfuscated_base36,
        ),
        (
            SnowflakeId::from_obfuscated_base62,
            SnowflakeId::to_obfuscated_base62,
        ),
        (
            SnowflakeId::from_obfuscated_crockford32,
            SnowflakeId::to_obfuscated_crockford32,
        ),
        (
            SnowflakeId::from_obfuscated_base58,
            SnowflakeId::to_obfuscated_base58,
        ),
    ];
    for (decode, encode) in codecs {
        if let Ok(id) = decode(text) {
            assert_eq!(decode(&encode(id)), Ok(id));
            accepted = true;
        }
    }
    if let Ok(id) = SnowflakeId::from_sqid(text) {
        let reencoded = id.to_sqid().expect("decoded snowflake must encode to sqid");
        assert_eq!(SnowflakeId::from_sqid(&reencoded), Ok(id));
        accepted = true;
    }
    if let Ok(prefixed) = PrefixedId::from_str(text) {
        let reparsed = PrefixedId::from_str(prefixed.as_str()).expect("prefixed as_str must parse");
        assert_eq!(
            (reparsed.prefix(), reparsed.id()),
            (prefixed.prefix(), prefixed.id())
        );
        let canonical = prefixed
            .id()
            .to_prefixed(prefixed.prefix())
            .expect("valid prefix");
        let recanon = PrefixedId::from_str(&canonical).expect("canonical prefixed must parse");
        assert_eq!(
            (recanon.prefix(), recanon.id()),
            (prefixed.prefix(), prefixed.id())
        );
        accepted = true;
    }
    let sqids = SqidCodec::default();
    if let Ok(nums) = sqids.decode_many(text) {
        assert_eq!(sqids.encode_many(&nums).as_deref(), Ok(text));
        accepted = true;
    }
    let short_gen = ShortCodeGenerator::default();
    if short_gen.validate(text).is_ok() {
        assert!(short_gen.is_valid(text));
        accepted = true;
    }
    accepted
}

/// 为 `id_codec` 提供覆盖各类编码与短码规则的初始合法样本。
pub fn seeds() -> Vec<(&'static str, Vec<u8>)> {
    let sample = SnowflakeId::from_parts(1_000_000, 7, 42).expect("valid sample");
    let sqids = SqidCodec::default();
    let entries = [
        sample.to_base36(),
        sample.to_base62(),
        sample.to_crockford32(),
        sample.to_base58(),
        sample.to_obfuscated_base36(),
        sample.to_obfuscated_base62(),
        sample.to_obfuscated_crockford32(),
        sample.to_obfuscated_base58(),
        sample.to_sqid().expect("sample sqid"),
        sample.to_prefixed("usr").expect("sample prefixed"),
        sqids.encode_many(&[1, 2, 3]).expect("sample sqid many"),
        "abcd2345".to_owned(),
    ];
    entries
        .into_iter()
        .map(|s| ("id_codec", s.into_bytes()))
        .collect()
}
