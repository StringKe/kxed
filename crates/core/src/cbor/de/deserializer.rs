use super::access::{BytesAccess, VariantAccess};
use super::{Bail, Head, Reader, FALSE, NULL, SCRATCH, TRUE, UNDEFINED};
use serde::de::{self, Visitor};

macro_rules! signed {
    ($($method:ident),*) => {$(
        fn $method<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Bail> {
            visitor.visit_i64(self.signed()?)
        }
    )*};
}

macro_rules! unsigned {
    ($($method:ident),*) => {$(
        fn $method<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Bail> {
            visitor.visit_u64(self.unsigned()?)
        }
    )*};
}

impl<'de> de::Deserializer<'de> for &mut Reader<'_> {
    type Error = Bail;

    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Bail> {
        match self.pull()? {
            Head::Unsigned(x) => visitor.visit_u64(x),
            Head::Negative(x) if i64::try_from(x).is_ok() => visitor.visit_i64(x as i64 ^ !0),
            Head::Negative(x) => visitor.visit_i128(i128::from(x) ^ !0),
            Head::Bytes(length) if length <= SCRATCH => visitor.visit_bytes(self.take(length)?),
            Head::Bytes(length) => visitor.visit_byte_buf(self.take(length)?.to_vec()),
            Head::Text(length) if length <= SCRATCH => visitor.visit_str(self.text(length)?),
            Head::Text(length) => visitor.visit_string(self.text(length)?.to_owned()),
            Head::Array(length) => self.sequence(length, visitor),
            Head::Map(length) => self.mapping(length, visitor),
            Head::Float(x) => visitor.visit_f64(x),
            Head::Simple(FALSE) => visitor.visit_bool(false),
            Head::Simple(TRUE) => visitor.visit_bool(true),
            Head::Simple(NULL | UNDEFINED) => visitor.visit_none(),
            Head::Simple(_) => Err(Bail),
        }
    }

    fn deserialize_bool<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Bail> {
        match self.pull()? {
            Head::Simple(FALSE) => visitor.visit_bool(false),
            Head::Simple(TRUE) => visitor.visit_bool(true),
            _ => Err(Bail),
        }
    }

    fn deserialize_f32<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Bail> {
        visitor.visit_f64(self.float()?)
    }

    fn deserialize_f64<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Bail> {
        visitor.visit_f64(self.float()?)
    }

    signed!(
        deserialize_i8,
        deserialize_i16,
        deserialize_i32,
        deserialize_i64
    );
    unsigned!(
        deserialize_u8,
        deserialize_u16,
        deserialize_u32,
        deserialize_u64
    );

    fn deserialize_i128<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Bail> {
        match self.pull()? {
            Head::Unsigned(x) => visitor.visit_i128(i128::from(x)),
            Head::Negative(x) => visitor.visit_i128(i128::from(x) ^ !0),
            _ => Err(Bail),
        }
    }

    fn deserialize_u128<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Bail> {
        visitor.visit_u128(u128::from(self.unsigned()?))
    }

    fn deserialize_char<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Bail> {
        let Head::Text(length @ 0..=4) = self.pull()? else {
            return Err(Bail);
        };
        let mut chars = self.text(length)?.chars();
        match (chars.next(), chars.next()) {
            (Some(value), None) => visitor.visit_char(value),
            _ => Err(Bail),
        }
    }

    fn deserialize_str<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Bail> {
        match self.pull()? {
            Head::Text(length) if length <= SCRATCH => visitor.visit_str(self.text(length)?),
            _ => Err(Bail),
        }
    }

    fn deserialize_string<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Bail> {
        let Head::Text(length) = self.pull()? else {
            return Err(Bail);
        };
        visitor.visit_string(self.text(length)?.to_owned())
    }

    fn deserialize_bytes<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Bail> {
        match self.pull()? {
            Head::Bytes(length) if length <= SCRATCH => visitor.visit_bytes(self.take(length)?),
            Head::Array(length) => self.sequence(length, visitor),
            _ => Err(Bail),
        }
    }

    fn deserialize_byte_buf<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Bail> {
        match self.pull()? {
            Head::Bytes(length) => visitor.visit_byte_buf(self.take(length)?.to_vec()),
            Head::Array(length) => self.sequence(length, visitor),
            _ => Err(Bail),
        }
    }

    fn deserialize_seq<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Bail> {
        match self.pull()? {
            Head::Array(length) => self.sequence(length, visitor),
            Head::Bytes(length) => visitor.visit_seq(BytesAccess::new(self.take(length)?)),
            _ => Err(Bail),
        }
    }

    fn deserialize_map<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Bail> {
        match self.pull()? {
            Head::Map(length) => self.mapping(length, visitor),
            _ => Err(Bail),
        }
    }

    fn deserialize_struct<V: Visitor<'de>>(
        self,
        _: &'static str,
        _: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Bail> {
        self.deserialize_map(visitor)
    }

    fn deserialize_tuple<V: Visitor<'de>>(self, _: usize, visitor: V) -> Result<V::Value, Bail> {
        self.deserialize_seq(visitor)
    }

    fn deserialize_tuple_struct<V: Visitor<'de>>(
        self,
        _: &'static str,
        _: usize,
        visitor: V,
    ) -> Result<V::Value, Bail> {
        self.deserialize_seq(visitor)
    }

    fn deserialize_identifier<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Bail> {
        match self.pull()? {
            Head::Text(length) if length <= SCRATCH => visitor.visit_str(self.text(length)?),
            Head::Bytes(length) if length <= SCRATCH => visitor.visit_bytes(self.take(length)?),
            _ => Err(Bail),
        }
    }

    fn deserialize_ignored_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Bail> {
        self.deserialize_any(visitor)
    }

    fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Bail> {
        match self.pull()? {
            Head::Simple(NULL | UNDEFINED) => visitor.visit_none(),
            head => {
                self.unread = Some(head);
                visitor.visit_some(self)
            }
        }
    }

    fn deserialize_unit<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Bail> {
        match self.pull()? {
            Head::Simple(NULL | UNDEFINED) => visitor.visit_unit(),
            _ => Err(Bail),
        }
    }

    fn deserialize_unit_struct<V: Visitor<'de>>(
        self,
        _: &'static str,
        visitor: V,
    ) -> Result<V::Value, Bail> {
        self.deserialize_unit(visitor)
    }

    fn deserialize_newtype_struct<V: Visitor<'de>>(
        self,
        _: &'static str,
        visitor: V,
    ) -> Result<V::Value, Bail> {
        visitor.visit_newtype_struct(self)
    }

    fn deserialize_enum<V: Visitor<'de>>(
        self,
        name: &'static str,
        _: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Bail> {
        self.enter_enum(name)?;
        self.nested(|me| visitor.visit_enum(VariantAccess::new(me)))
    }

    fn is_human_readable(&self) -> bool {
        false
    }
}
