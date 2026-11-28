use super::{
    Compound, Done, Failure, Serializer, MAJOR_ARRAY, MAJOR_BYTES, MAJOR_MAP, MAJOR_NEGATIVE,
    MAJOR_UNSIGNED, NULL, TAG_BIGNEG, TAG_BIGPOS, TAG_NAME,
};
use serde::ser::{self, Serialize};

impl<'a, 'b> ser::Serializer for &'a mut Serializer<'b> {
    type Ok = ();
    type Error = Failure;
    type SerializeSeq = Compound<'a, 'b>;
    type SerializeTuple = Compound<'a, 'b>;
    type SerializeTupleStruct = Compound<'a, 'b>;
    type SerializeTupleVariant = Compound<'a, 'b>;
    type SerializeMap = Compound<'a, 'b>;
    type SerializeStruct = Compound<'a, 'b>;
    type SerializeStructVariant = Compound<'a, 'b>;

    #[inline]
    fn serialize_bool(self, v: bool) -> Done {
        self.put(&[0xf4 | u8::from(v)])
    }
    #[inline]
    fn serialize_i8(self, v: i8) -> Done {
        self.serialize_i64(v.into())
    }
    #[inline]
    fn serialize_i16(self, v: i16) -> Done {
        self.serialize_i64(v.into())
    }
    #[inline]
    fn serialize_i32(self, v: i32) -> Done {
        self.serialize_i64(v.into())
    }
    #[inline]
    fn serialize_i64(self, v: i64) -> Done {
        match v.is_negative() {
            false => self.head(MAJOR_UNSIGNED, v as u64),
            true => self.head(MAJOR_NEGATIVE, v as u64 ^ !0),
        }
    }
    fn serialize_i128(self, v: i128) -> Done {
        let (negative, raw) = match v.is_negative() {
            false => (false, v as u128),
            true => (true, v as u128 ^ !0),
        };
        match (negative, u64::try_from(raw)) {
            (false, Ok(small)) => self.head(MAJOR_UNSIGNED, small),
            (true, Ok(small)) => self.head(MAJOR_NEGATIVE, small),
            (false, Err(_)) => self.bignum(TAG_BIGPOS, raw),
            (true, Err(_)) => self.bignum(TAG_BIGNEG, raw),
        }
    }
    #[inline]
    fn serialize_u8(self, v: u8) -> Done {
        self.head(MAJOR_UNSIGNED, v.into())
    }
    #[inline]
    fn serialize_u16(self, v: u16) -> Done {
        self.head(MAJOR_UNSIGNED, v.into())
    }
    #[inline]
    fn serialize_u32(self, v: u32) -> Done {
        self.head(MAJOR_UNSIGNED, v.into())
    }
    #[inline]
    fn serialize_u64(self, v: u64) -> Done {
        self.head(MAJOR_UNSIGNED, v)
    }
    fn serialize_u128(self, v: u128) -> Done {
        match u64::try_from(v) {
            Ok(small) => self.head(MAJOR_UNSIGNED, small),
            Err(_) => self.bignum(TAG_BIGPOS, v),
        }
    }
    fn serialize_f32(self, v: f32) -> Done {
        self.float(v.into())
    }
    fn serialize_f64(self, v: f64) -> Done {
        self.float(v)
    }
    fn serialize_char(self, v: char) -> Done {
        self.text(v.encode_utf8(&mut [0; 4]))
    }
    #[inline]
    fn serialize_str(self, v: &str) -> Done {
        self.text(v)
    }
    fn serialize_bytes(self, v: &[u8]) -> Done {
        self.head(MAJOR_BYTES, v.len() as u64)?;
        self.put(v)
    }
    #[inline]
    fn serialize_none(self) -> Done {
        self.put(&[NULL])
    }
    #[inline]
    fn serialize_some<U: ?Sized + Serialize>(self, value: &U) -> Done {
        value.serialize(self)
    }
    fn serialize_unit(self) -> Done {
        self.put(&[NULL])
    }
    fn serialize_unit_struct(self, _name: &'static str) -> Done {
        self.put(&[NULL])
    }
    fn serialize_unit_variant(
        self,
        _name: &'static str,
        _index: u32,
        variant: &'static str,
    ) -> Done {
        self.text(variant)
    }
    #[inline]
    fn serialize_newtype_struct<U: ?Sized + Serialize>(
        self,
        _name: &'static str,
        value: &U,
    ) -> Done {
        value.serialize(self)
    }
    fn serialize_newtype_variant<U: ?Sized + Serialize>(
        self,
        name: &'static str,
        _index: u32,
        variant: &'static str,
        value: &U,
    ) -> Done {
        if name != TAG_NAME || variant != "@@UNTAGGED@@" {
            self.variant(variant)?;
        }
        value.serialize(self)
    }
    #[inline]
    fn serialize_seq(self, length: Option<usize>) -> Result<Compound<'a, 'b>, Failure> {
        self.open(MAJOR_ARRAY, length)
    }
    #[inline]
    fn serialize_tuple(self, length: usize) -> Result<Compound<'a, 'b>, Failure> {
        self.open(MAJOR_ARRAY, Some(length))
    }
    fn serialize_tuple_struct(
        self,
        _name: &'static str,
        length: usize,
    ) -> Result<Compound<'a, 'b>, Failure> {
        self.open(MAJOR_ARRAY, Some(length))
    }
    fn serialize_tuple_variant(
        self,
        name: &'static str,
        _index: u32,
        variant: &'static str,
        length: usize,
    ) -> Result<Compound<'a, 'b>, Failure> {
        if name == TAG_NAME {
            return Err(Failure::Unsupported);
        }
        self.variant(variant)?;
        self.open(MAJOR_ARRAY, Some(length))
    }
    #[inline]
    fn serialize_map(self, length: Option<usize>) -> Result<Compound<'a, 'b>, Failure> {
        self.open(MAJOR_MAP, length)
    }
    #[inline]
    fn serialize_struct(
        self,
        _name: &'static str,
        length: usize,
    ) -> Result<Compound<'a, 'b>, Failure> {
        self.open(MAJOR_MAP, Some(length))
    }
    fn serialize_struct_variant(
        self,
        _name: &'static str,
        _index: u32,
        variant: &'static str,
        length: usize,
    ) -> Result<Compound<'a, 'b>, Failure> {
        self.variant(variant)?;
        self.open(MAJOR_MAP, Some(length))
    }
    fn is_human_readable(&self) -> bool {
        false
    }
}
