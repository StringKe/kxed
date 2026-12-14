use super::{IdError, SnowflakeId, SnowflakeSerdeTarget};
use serde::de::{self, Visitor};
use serde::{Deserializer, Serializer};
use std::fmt;
use std::marker::PhantomData;

fn encode_target<T, E, F>(value: &T, encode: F) -> Result<String, E>
where
    T: SnowflakeSerdeTarget,
    E: serde::ser::Error,
    F: FnOnce(SnowflakeId) -> Result<String, IdError>,
{
    let raw = value.to_i64_raw();
    if raw < 0 {
        return Err(E::custom("id must be non-negative"));
    }
    let id = SnowflakeId::from_i64(raw).map_err(E::custom)?;
    encode(id).map_err(E::custom)
}

struct CodecStringVisitor<T, F> {
    decode: F,
    _marker: PhantomData<T>,
}

impl<T, F> Visitor<'_> for CodecStringVisitor<T, F>
where
    T: SnowflakeSerdeTarget,
    F: FnOnce(&str) -> Result<SnowflakeId, IdError>,
{
    type Value = T;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("an encoded snowflake id string")
    }

    fn visit_str<E: de::Error>(self, value: &str) -> Result<Self::Value, E> {
        let id = (self.decode)(value).map_err(E::custom)?;
        T::from_i64_raw(id.as_i64()).map_err(E::custom)
    }
}

struct OptCodecStringVisitor<T, F> {
    decode: F,
    _marker: PhantomData<T>,
}

impl<'de, T, F> Visitor<'de> for OptCodecStringVisitor<T, F>
where
    T: SnowflakeSerdeTarget,
    F: FnOnce(&str) -> Result<SnowflakeId, IdError>,
{
    type Value = Option<T>;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("null or an encoded snowflake id string")
    }

    fn visit_none<E: de::Error>(self) -> Result<Self::Value, E> {
        Ok(None)
    }

    fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
        Ok(None)
    }

    fn visit_some<D: Deserializer<'de>>(self, deserializer: D) -> Result<Self::Value, D::Error> {
        deserializer
            .deserialize_str(CodecStringVisitor {
                decode: self.decode,
                _marker: PhantomData,
            })
            .map(Some)
    }
}

/// 生成成对的 `serde_<codec>` 与 `serde_opt_<codec>`，避免每种文本格式手写重复 `Visitor`。
macro_rules! define_string_codec_modules {
    ($($mod_name:ident, $opt_mod_name:ident, $doc:literal, $opt_doc:literal => $encode:expr, $decode:expr;)+) => {
        $(
            #[doc = $doc]
            pub mod $mod_name {
                use super::*;

                /// 将非负 64 位 ID 序列化为目标文本格式。
                pub fn serialize<T, S>(value: &T, serializer: S) -> Result<S::Ok, S::Error>
                where
                    T: SnowflakeSerdeTarget,
                    S: Serializer,
                {
                    serializer.serialize_str(&encode_target::<T, S::Error, _>(value, $encode)?)
                }

                /// 从目标文本格式反序列化还原 `T`。
                pub fn deserialize<'de, T, D>(deserializer: D) -> Result<T, D::Error>
                where
                    T: SnowflakeSerdeTarget,
                    D: Deserializer<'de>,
                {
                    deserializer.deserialize_str(CodecStringVisitor {
                        decode: $decode,
                        _marker: PhantomData,
                    })
                }
            }

            #[doc = $opt_doc]
            pub mod $opt_mod_name {
                use super::*;

                /// 将 `Option<T>` 序列化为目标文本格式或 `null`。
                pub fn serialize<T, S>(value: &Option<T>, serializer: S) -> Result<S::Ok, S::Error>
                where
                    T: SnowflakeSerdeTarget,
                    S: Serializer,
                {
                    match value {
                        Some(inner) => serializer
                            .serialize_some(&encode_target::<T, S::Error, _>(inner, $encode)?),
                        None => serializer.serialize_none(),
                    }
                }

                /// 从 `null` 或目标文本格式反序列化还原 `Option<T>`。
                pub fn deserialize<'de, T, D>(deserializer: D) -> Result<Option<T>, D::Error>
                where
                    T: SnowflakeSerdeTarget,
                    D: Deserializer<'de>,
                {
                    deserializer.deserialize_option(OptCodecStringVisitor {
                        decode: $decode,
                        _marker: PhantomData,
                    })
                }
            }
        )+
    };
}

define_string_codec_modules! {
    serde_base36, serde_opt_base36, "以明文 Base36 字符串编解码 64 位 ID 的 `serde` 模块。", "适用于 `Option<T>` 的明文 Base36 `serde` 编解码模块。" => |id: SnowflakeId| Ok(id.to_base36()), SnowflakeId::from_base36;
    serde_base62, serde_opt_base62, "以明文 Base62 字符串编解码 64 位 ID 的 `serde` 模块。", "适用于 `Option<T>` 的明文 Base62 `serde` 编解码模块。" => |id: SnowflakeId| Ok(id.to_base62()), SnowflakeId::from_base62;
    serde_crockford32, serde_opt_crockford32, "以明文 Crockford Base32 字符串编解码 64 位 ID 的 `serde` 模块。", "适用于 `Option<T>` 的明文 Crockford Base32 `serde` 编解码模块。" => |id: SnowflakeId| Ok(id.to_crockford32()), SnowflakeId::from_crockford32;
    serde_obfuscated_base36, serde_opt_obfuscated_base36, "以混淆 Base36 字符串编解码 64 位 ID 的 `serde` 模块（隐藏时序递增）。", "适用于 `Option<T>` 的混淆 Base36 `serde` 编解码模块。" => |id: SnowflakeId| Ok(id.to_obfuscated_base36()), SnowflakeId::from_obfuscated_base36;
    serde_obfuscated_base62, serde_opt_obfuscated_base62, "以混淆 Base62 字符串编解码 64 位 ID 的 `serde` 模块（隐藏时序递增）。", "适用于 `Option<T>` 的混淆 Base62 `serde` 编解码模块。" => |id: SnowflakeId| Ok(id.to_obfuscated_base62()), SnowflakeId::from_obfuscated_base62;
    serde_sqid, serde_opt_sqid, "以混淆 Sqid 字符串编解码 64 位 ID 的 `serde` 模块。", "适用于 `Option<T>` 的混淆 Sqid `serde` 编解码模块。" => SnowflakeId::to_sqid, SnowflakeId::from_sqid;
}
