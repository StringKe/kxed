use std::fmt::{self, Display, Formatter};
use std::marker::PhantomData;
use std::str::FromStr;

/// 人读格式（JSON、URL 路径与查询参数）里 id 是 `Display` 的文本，响应里拿到的就是能原样查询的 id；二进制格式（postcard 帧与持久信封、CBOR）委托给 `$raw` 的 derive，已有的 wire 与落库字节不变。
macro_rules! readable_as_text {
    ($id:ty, $raw:ty) => {
        impl serde::Serialize for $id {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                if serializer.is_human_readable() {
                    serializer.collect_str(self)
                } else {
                    serde::Serialize::serialize(&<$raw>::from(*self), serializer)
                }
            }
        }

        impl<'de> serde::Deserialize<'de> for $id {
            fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                if deserializer.is_human_readable() {
                    deserializer
                        .deserialize_str($crate::task::task_id::text_serde::Text::<$id>::new())
                } else {
                    <$raw as serde::Deserialize>::deserialize(deserializer).map(<$id>::from)
                }
            }
        }
    };
}

pub(crate) use readable_as_text;

pub(crate) struct Text<T>(PhantomData<T>);

impl<T> Text<T> {
    pub(crate) const fn new() -> Self {
        Self(PhantomData)
    }
}

impl<T> serde::de::Visitor<'_> for Text<T>
where
    T: FromStr,
    T::Err: Display,
{
    type Value = T;

    fn expecting(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        formatter.write_str("an id in its text form")
    }

    fn visit_str<E: serde::de::Error>(self, value: &str) -> Result<T, E> {
        value.parse().map_err(E::custom)
    }
}
