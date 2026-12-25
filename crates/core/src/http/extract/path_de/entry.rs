//! 单个路径参数项的反序列化器，支持标量/单值与 `(name, value)` 二元组序列。

use super::{PathDeError, PathDeserializer};
use serde::de::{self, DeserializeSeed, SeqAccess, Visitor};

/// 单个路径参数项的反序列化器：标量/单值取参数值，二元组 `(K, V)` 取 `(name, value)`（支持 `Path<Vec<(String, String)>>`）。
pub(super) struct PathEntryDeserializer<'a>(pub(super) &'a (Box<str>, String));

macro_rules! forward_entry_to_value {
    ($($fn_name:ident),* $(,)?) => {
        $(
            fn $fn_name<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
                PathDeserializer(std::slice::from_ref(self.0)).$fn_name(visitor)
            }
        )*
    };
}

impl<'de> de::Deserializer<'de> for PathEntryDeserializer<'de> {
    type Error = PathDeError;

    forward_entry_to_value!(
        deserialize_any,
        deserialize_bool,
        deserialize_i8,
        deserialize_i16,
        deserialize_i32,
        deserialize_i64,
        deserialize_i128,
        deserialize_u8,
        deserialize_u16,
        deserialize_u32,
        deserialize_u64,
        deserialize_u128,
        deserialize_f32,
        deserialize_f64,
        deserialize_char,
        deserialize_str,
        deserialize_string,
        deserialize_bytes,
        deserialize_byte_buf,
        deserialize_option,
        deserialize_unit,
        deserialize_identifier,
        deserialize_ignored_any,
        deserialize_map,
    );

    fn deserialize_unit_struct<V: Visitor<'de>>(
        self,
        name: &'static str,
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        PathDeserializer(std::slice::from_ref(self.0)).deserialize_unit_struct(name, visitor)
    }

    fn deserialize_newtype_struct<V: Visitor<'de>>(
        self,
        name: &'static str,
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        PathDeserializer(std::slice::from_ref(self.0)).deserialize_newtype_struct(name, visitor)
    }

    fn deserialize_seq<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        visitor.visit_seq(KeyValuePairSeq {
            pair: self.0,
            index: 0,
        })
    }

    fn deserialize_tuple<V: Visitor<'de>>(
        self,
        len: usize,
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        if len != 2 {
            return Err(PathDeError::wiring(format!(
                "wrong number of path parameters: expected {len}, found 2"
            )));
        }
        self.deserialize_seq(visitor)
    }

    fn deserialize_tuple_struct<V: Visitor<'de>>(
        self,
        _name: &'static str,
        len: usize,
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        self.deserialize_tuple(len, visitor)
    }

    fn deserialize_struct<V: Visitor<'de>>(
        self,
        name: &'static str,
        fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        PathDeserializer(std::slice::from_ref(self.0)).deserialize_struct(name, fields, visitor)
    }

    fn deserialize_enum<V: Visitor<'de>>(
        self,
        name: &'static str,
        variants: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        PathDeserializer(std::slice::from_ref(self.0)).deserialize_enum(name, variants, visitor)
    }
}

struct KeyValuePairSeq<'a> {
    pair: &'a (Box<str>, String),
    index: u8,
}

impl<'de> SeqAccess<'de> for KeyValuePairSeq<'de> {
    type Error = PathDeError;

    fn next_element_seed<T: DeserializeSeed<'de>>(
        &mut self,
        seed: T,
    ) -> Result<Option<T::Value>, Self::Error> {
        match self.index {
            0 => {
                self.index = 1;
                seed.deserialize(de::value::BorrowedStrDeserializer::new(
                    self.pair.0.as_ref(),
                ))
                .map(Some)
            }
            1 => {
                self.index = 2;
                seed.deserialize(PathDeserializer(std::slice::from_ref(self.pair)))
                    .map(Some)
            }
            _ => Ok(None),
        }
    }
}
