use crate::task::durable::followers::{Follower, Followers};
use serde::ser::{self, Impossible, Serialize, SerializeStruct, Serializer};
use std::fmt;

const CHAIN_DIGEST_DOMAIN: &str = "kxed.task.idempotency.chain.v1";

/// 提取整条后继链的稳定业务摘要：覆盖 `then` 与 `catch` 两个分支、各环顺序及每环的稳定身份与递归指纹，忽略信封中的追踪号、请求号与随机密文。
pub(super) fn followers_digest(followers: &Followers) -> Option<[u8; 32]> {
    if followers.is_empty() {
        return None;
    }
    let then: Vec<FollowerIdentity> = followers.then.iter().map(extract).collect();
    let catch: Vec<FollowerIdentity> = followers.catch.iter().map(extract).collect();
    let bytes = postcard::to_stdvec(&(then, catch))
        .expect("follower identities always serialize with postcard");
    Some(blake3::derive_key(CHAIN_DIGEST_DOMAIN, &bytes))
}

#[derive(serde::Serialize)]
struct FollowerIdentity {
    mode: Vec<u8>,
    kind: Vec<u8>,
    name: Vec<u8>,
    version: Vec<u8>,
    fingerprint: Vec<u8>,
}

fn extract(follower: &Follower) -> FollowerIdentity {
    follower
        .serialize(Extractor)
        .expect("Follower always serializes as a struct with stable identity fields")
}

#[derive(Debug)]
struct ExtractError(String);

impl fmt::Display for ExtractError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ExtractError {}

impl ser::Error for ExtractError {
    fn custom<T: fmt::Display>(msg: T) -> Self {
        Self(msg.to_string())
    }
}

struct Extractor;

struct StructExtractor {
    mode: Option<Vec<u8>>,
    kind: Option<Vec<u8>>,
    name: Option<Vec<u8>>,
    version: Option<Vec<u8>>,
    fingerprint: Option<Vec<u8>>,
}

impl SerializeStruct for StructExtractor {
    type Ok = FollowerIdentity;
    type Error = ExtractError;

    fn serialize_field<T: ?Sized + Serialize>(
        &mut self,
        key: &'static str,
        value: &T,
    ) -> Result<(), Self::Error> {
        let slot = match key {
            "mode" => &mut self.mode,
            "kind" => &mut self.kind,
            "name" => &mut self.name,
            "version" => &mut self.version,
            "fingerprint" => &mut self.fingerprint,
            _ => return Ok(()),
        };
        *slot = Some(postcard::to_stdvec(value).map_err(|error| ExtractError(error.to_string()))?);
        Ok(())
    }

    fn end(self) -> Result<Self::Ok, Self::Error> {
        Ok(FollowerIdentity {
            mode: self
                .mode
                .ok_or_else(|| ExtractError("missing mode".into()))?,
            kind: self
                .kind
                .ok_or_else(|| ExtractError("missing kind".into()))?,
            name: self
                .name
                .ok_or_else(|| ExtractError("missing name".into()))?,
            version: self
                .version
                .ok_or_else(|| ExtractError("missing version".into()))?,
            fingerprint: self
                .fingerprint
                .ok_or_else(|| ExtractError("missing fingerprint".into()))?,
        })
    }
}

fn unexpected() -> ExtractError {
    ExtractError("expected Follower struct".into())
}

impl Serializer for Extractor {
    type Ok = FollowerIdentity;
    type Error = ExtractError;
    type SerializeSeq = Impossible<Self::Ok, Self::Error>;
    type SerializeTuple = Impossible<Self::Ok, Self::Error>;
    type SerializeTupleStruct = Impossible<Self::Ok, Self::Error>;
    type SerializeTupleVariant = Impossible<Self::Ok, Self::Error>;
    type SerializeMap = Impossible<Self::Ok, Self::Error>;
    type SerializeStruct = StructExtractor;
    type SerializeStructVariant = Impossible<Self::Ok, Self::Error>;

    fn serialize_struct(
        self,
        _name: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeStruct, Self::Error> {
        Ok(StructExtractor {
            mode: None,
            kind: None,
            name: None,
            version: None,
            fingerprint: None,
        })
    }

    fn serialize_bool(self, _: bool) -> Result<Self::Ok, Self::Error> {
        Err(unexpected())
    }
    fn serialize_i8(self, _: i8) -> Result<Self::Ok, Self::Error> {
        Err(unexpected())
    }
    fn serialize_i16(self, _: i16) -> Result<Self::Ok, Self::Error> {
        Err(unexpected())
    }
    fn serialize_i32(self, _: i32) -> Result<Self::Ok, Self::Error> {
        Err(unexpected())
    }
    fn serialize_i64(self, _: i64) -> Result<Self::Ok, Self::Error> {
        Err(unexpected())
    }
    fn serialize_u8(self, _: u8) -> Result<Self::Ok, Self::Error> {
        Err(unexpected())
    }
    fn serialize_u16(self, _: u16) -> Result<Self::Ok, Self::Error> {
        Err(unexpected())
    }
    fn serialize_u32(self, _: u32) -> Result<Self::Ok, Self::Error> {
        Err(unexpected())
    }
    fn serialize_u64(self, _: u64) -> Result<Self::Ok, Self::Error> {
        Err(unexpected())
    }
    fn serialize_f32(self, _: f32) -> Result<Self::Ok, Self::Error> {
        Err(unexpected())
    }
    fn serialize_f64(self, _: f64) -> Result<Self::Ok, Self::Error> {
        Err(unexpected())
    }
    fn serialize_char(self, _: char) -> Result<Self::Ok, Self::Error> {
        Err(unexpected())
    }
    fn serialize_str(self, _: &str) -> Result<Self::Ok, Self::Error> {
        Err(unexpected())
    }
    fn serialize_bytes(self, _: &[u8]) -> Result<Self::Ok, Self::Error> {
        Err(unexpected())
    }
    fn serialize_none(self) -> Result<Self::Ok, Self::Error> {
        Err(unexpected())
    }
    fn serialize_some<T: ?Sized + Serialize>(self, _: &T) -> Result<Self::Ok, Self::Error> {
        Err(unexpected())
    }
    fn serialize_unit(self) -> Result<Self::Ok, Self::Error> {
        Err(unexpected())
    }
    fn serialize_unit_struct(self, _: &'static str) -> Result<Self::Ok, Self::Error> {
        Err(unexpected())
    }
    fn serialize_unit_variant(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
    ) -> Result<Self::Ok, Self::Error> {
        Err(unexpected())
    }
    fn serialize_newtype_struct<T: ?Sized + Serialize>(
        self,
        _: &'static str,
        _: &T,
    ) -> Result<Self::Ok, Self::Error> {
        Err(unexpected())
    }
    fn serialize_newtype_variant<T: ?Sized + Serialize>(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
        _: &T,
    ) -> Result<Self::Ok, Self::Error> {
        Err(unexpected())
    }
    fn serialize_seq(self, _: Option<usize>) -> Result<Self::SerializeSeq, Self::Error> {
        Err(unexpected())
    }
    fn serialize_tuple(self, _: usize) -> Result<Self::SerializeTuple, Self::Error> {
        Err(unexpected())
    }
    fn serialize_tuple_struct(
        self,
        _: &'static str,
        _: usize,
    ) -> Result<Self::SerializeTupleStruct, Self::Error> {
        Err(unexpected())
    }
    fn serialize_tuple_variant(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
        _: usize,
    ) -> Result<Self::SerializeTupleVariant, Self::Error> {
        Err(unexpected())
    }
    fn serialize_map(self, _: Option<usize>) -> Result<Self::SerializeMap, Self::Error> {
        Err(unexpected())
    }
    fn serialize_struct_variant(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
        _: usize,
    ) -> Result<Self::SerializeStructVariant, Self::Error> {
        Err(unexpected())
    }
}
