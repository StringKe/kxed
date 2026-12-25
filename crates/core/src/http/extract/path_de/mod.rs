//! 路径参数反序列化器（支持单值、元组与结构体）。

mod entry;
#[cfg(test)]
mod tests;

use crate::handler::AppErr;
use entry::PathEntryDeserializer;
use http::StatusCode;
use serde::de::{self, DeserializeSeed, MapAccess, SeqAccess, Visitor};
use std::fmt;

#[derive(Debug)]
pub(super) struct PathDeError {
    wiring: bool,
    message: String,
}

impl PathDeError {
    fn bad_request(message: impl Into<String>) -> Self {
        Self {
            wiring: false,
            message: message.into(),
        }
    }

    fn wiring(message: impl Into<String>) -> Self {
        Self {
            wiring: true,
            message: message.into(),
        }
    }

    pub(super) fn into_app_err(self) -> AppErr {
        if self.wiring {
            AppErr::wiring(self.message).with_code("invalid_path")
        } else {
            AppErr::new(StatusCode::BAD_REQUEST, self.message).with_code("invalid_path")
        }
    }
}

impl fmt::Display for PathDeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for PathDeError {}

impl de::Error for PathDeError {
    fn custom<T: fmt::Display>(msg: T) -> Self {
        Self::bad_request(msg.to_string())
    }
}

pub(super) struct PathDeserializer<'a>(pub(super) &'a [(Box<str>, String)]);

impl<'a> PathDeserializer<'a> {
    fn single(&self) -> Result<&'a str, PathDeError> {
        match self.0 {
            [(_, value)] => Ok(value.as_str()),
            [] => Err(PathDeError::wiring("no path parameters in route")),
            _ => Err(PathDeError::wiring(format!(
                "expected 1 path parameter, found {}",
                self.0.len()
            ))),
        }
    }
}

macro_rules! parse_single {
    ($fn_name:ident, $visit:ident, $ty:ty) => {
        fn $fn_name<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
            let raw = self.single()?;
            let parsed = raw.parse::<$ty>().map_err(|e| {
                PathDeError::bad_request(format!("invalid path param `{raw}`: {e}"))
            })?;
            visitor.$visit(parsed)
        }
    };
}

impl<'de> de::Deserializer<'de> for PathDeserializer<'de> {
    type Error = PathDeError;

    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        match self.0 {
            [(_, value)] => visitor.visit_borrowed_str(value.as_str()),
            _ => self.deserialize_map(visitor),
        }
    }

    parse_single!(deserialize_bool, visit_bool, bool);
    parse_single!(deserialize_i8, visit_i8, i8);
    parse_single!(deserialize_i16, visit_i16, i16);
    parse_single!(deserialize_i32, visit_i32, i32);
    parse_single!(deserialize_i64, visit_i64, i64);
    parse_single!(deserialize_i128, visit_i128, i128);
    parse_single!(deserialize_u8, visit_u8, u8);
    parse_single!(deserialize_u16, visit_u16, u16);
    parse_single!(deserialize_u32, visit_u32, u32);
    parse_single!(deserialize_u64, visit_u64, u64);
    parse_single!(deserialize_u128, visit_u128, u128);
    parse_single!(deserialize_f32, visit_f32, f32);
    parse_single!(deserialize_f64, visit_f64, f64);
    parse_single!(deserialize_char, visit_char, char);

    fn deserialize_str<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        visitor.visit_borrowed_str(self.single()?)
    }

    fn deserialize_string<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        visitor.visit_string(self.single()?.to_owned())
    }

    fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        visitor.visit_some(self)
    }

    fn deserialize_newtype_struct<V: Visitor<'de>>(
        self,
        _name: &'static str,
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        visitor.visit_newtype_struct(self)
    }

    fn deserialize_seq<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        visitor.visit_seq(PathSeq(self.0.iter()))
    }

    fn deserialize_tuple<V: Visitor<'de>>(
        self,
        len: usize,
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        if self.0.len() != len {
            return Err(PathDeError::wiring(format!(
                "wrong number of path parameters: expected {len}, found {}",
                self.0.len()
            )));
        }
        visitor.visit_seq(PathSeq(self.0.iter()))
    }

    fn deserialize_tuple_struct<V: Visitor<'de>>(
        self,
        _name: &'static str,
        len: usize,
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        self.deserialize_tuple(len, visitor)
    }

    fn deserialize_map<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        visitor.visit_map(PathMap {
            iter: self.0.iter(),
            current: None,
        })
    }

    fn deserialize_struct<V: Visitor<'de>>(
        self,
        _name: &'static str,
        _fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        self.deserialize_map(visitor)
    }

    fn deserialize_enum<V: Visitor<'de>>(
        self,
        _name: &'static str,
        _variants: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        visitor.visit_enum(de::value::BorrowedStrDeserializer::new(self.single()?))
    }

    serde::forward_to_deserialize_any! {
        bytes byte_buf unit unit_struct identifier ignored_any
    }
}

struct PathSeq<'a>(std::slice::Iter<'a, (Box<str>, String)>);

impl<'de> SeqAccess<'de> for PathSeq<'de> {
    type Error = PathDeError;

    fn next_element_seed<T: DeserializeSeed<'de>>(
        &mut self,
        seed: T,
    ) -> Result<Option<T::Value>, Self::Error> {
        let Some(item) = self.0.next() else {
            return Ok(None);
        };
        seed.deserialize(PathEntryDeserializer(item)).map(Some)
    }
}

struct PathMap<'a> {
    iter: std::slice::Iter<'a, (Box<str>, String)>,
    current: Option<&'a (Box<str>, String)>,
}

impl<'de> MapAccess<'de> for PathMap<'de> {
    type Error = PathDeError;

    fn next_key_seed<K: DeserializeSeed<'de>>(
        &mut self,
        seed: K,
    ) -> Result<Option<K::Value>, Self::Error> {
        let Some(item) = self.iter.next() else {
            return Ok(None);
        };
        self.current = Some(item);
        seed.deserialize(de::value::BorrowedStrDeserializer::new(item.0.as_ref()))
            .map(Some)
    }

    fn next_value_seed<V: DeserializeSeed<'de>>(
        &mut self,
        seed: V,
    ) -> Result<V::Value, Self::Error> {
        let item = self
            .current
            .take()
            .ok_or_else(|| PathDeError::wiring("missing map value"))?;
        seed.deserialize(PathDeserializer(std::slice::from_ref(item)))
    }
}
