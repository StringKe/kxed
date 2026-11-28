use super::{Bail, Reader};
use serde::de::{self, DeserializeSeed, IntoDeserializer, Visitor};

/// 定长数组或 map 的元素迭代：剩余个数先扣减再读，读不出或未读完声明的元素数就整体放弃。
pub(super) struct Counted<'r, 'a> {
    reader: &'r mut Reader<'a>,
    remaining: &'r mut usize,
}

impl<'r, 'a> Counted<'r, 'a> {
    pub(super) fn new(reader: &'r mut Reader<'a>, remaining: &'r mut usize) -> Self {
        Self { reader, remaining }
    }

    fn advance(&mut self) -> bool {
        match *self.remaining {
            0 => false,
            _ => {
                *self.remaining -= 1;
                true
            }
        }
    }
}

const MAX_SIZE_HINT: usize = 1024;

impl<'de> de::SeqAccess<'de> for Counted<'_, '_> {
    type Error = Bail;

    #[inline]
    fn next_element_seed<S: DeserializeSeed<'de>>(
        &mut self,
        seed: S,
    ) -> Result<Option<S::Value>, Bail> {
        if !self.advance() {
            return Ok(None);
        }
        seed.deserialize(&mut *self.reader).map(Some)
    }

    fn size_hint(&self) -> Option<usize> {
        Some(
            (*self.remaining)
                .min(self.reader.remaining_bytes())
                .min(MAX_SIZE_HINT),
        )
    }
}

impl<'de> de::MapAccess<'de> for Counted<'_, '_> {
    type Error = Bail;

    #[inline]
    fn next_key_seed<S: DeserializeSeed<'de>>(
        &mut self,
        seed: S,
    ) -> Result<Option<S::Value>, Bail> {
        if !self.advance() {
            return Ok(None);
        }
        seed.deserialize(&mut *self.reader).map(Some)
    }

    #[inline]
    fn next_value_seed<S: DeserializeSeed<'de>>(&mut self, seed: S) -> Result<S::Value, Bail> {
        seed.deserialize(&mut *self.reader)
    }

    fn size_hint(&self) -> Option<usize> {
        Some(
            (*self.remaining)
                .min(self.reader.remaining_bytes() / 2)
                .min(MAX_SIZE_HINT),
        )
    }
}

/// 字节串当作 `u8` 序列读，`Vec<u8>` 因此能读到别处写成 bytes 的值。
pub(super) struct BytesAccess<'a> {
    rest: &'a [u8],
}

impl<'a> BytesAccess<'a> {
    pub(super) fn new(bytes: &'a [u8]) -> Self {
        Self { rest: bytes }
    }
}

impl<'de> de::SeqAccess<'de> for BytesAccess<'_> {
    type Error = Bail;

    fn next_element_seed<S: DeserializeSeed<'de>>(
        &mut self,
        seed: S,
    ) -> Result<Option<S::Value>, Bail> {
        let Some((first, rest)) = self.rest.split_first() else {
            return Ok(None);
        };
        self.rest = rest;
        seed.deserialize(IntoDeserializer::<'de, Bail>::into_deserializer(*first))
            .map(Some)
    }

    fn size_hint(&self) -> Option<usize> {
        Some(self.rest.len())
    }
}

/// enum 的变体名与载荷共用同一个读取器，`unit` 变体不消费后续字节，与 ciborium 一致。
pub(super) struct VariantAccess<'r, 'a> {
    reader: &'r mut Reader<'a>,
}

impl<'r, 'a> VariantAccess<'r, 'a> {
    pub(super) fn new(reader: &'r mut Reader<'a>) -> Self {
        Self { reader }
    }
}

impl<'de, 'r, 'a> de::EnumAccess<'de> for VariantAccess<'r, 'a> {
    type Error = Bail;
    type Variant = Self;

    fn variant_seed<S: DeserializeSeed<'de>>(self, seed: S) -> Result<(S::Value, Self), Bail> {
        let variant = seed.deserialize(&mut *self.reader)?;
        Ok((variant, self))
    }
}

impl<'de> de::VariantAccess<'de> for VariantAccess<'_, '_> {
    type Error = Bail;

    fn unit_variant(self) -> Result<(), Bail> {
        Ok(())
    }

    fn newtype_variant_seed<S: DeserializeSeed<'de>>(self, seed: S) -> Result<S::Value, Bail> {
        seed.deserialize(&mut *self.reader)
    }

    fn tuple_variant<V: Visitor<'de>>(self, _: usize, visitor: V) -> Result<V::Value, Bail> {
        de::Deserializer::deserialize_any(&mut *self.reader, visitor)
    }

    fn struct_variant<V: Visitor<'de>>(
        self,
        _: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Bail> {
        de::Deserializer::deserialize_any(&mut *self.reader, visitor)
    }
}
