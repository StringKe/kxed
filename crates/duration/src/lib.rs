//! 配置项与命令输出共用的时长文本与 RFC 3339 时刻。
//! 不依赖 workspace 其他成员：`kxed-macros` 在展开期解析 `task` 属性时使用同一份实现，运行期配置与编译期校验因此接受完全相同的写法。

mod duration;
mod timestamp;

pub use duration::{format_duration, parse_duration, Error};
pub use timestamp::format_rfc3339_seconds;

/// FNV-1a 64：宏展开期与运行期共用的 wire 形状指纹哈希，保证两端完全一致。
#[doc(hidden)]
pub const fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    let mut offset = 0;
    while offset < bytes.len() {
        hash ^= bytes[offset] as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        offset += 1;
    }
    hash
}

use serde::{de, Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;
use std::ops::{Deref, DerefMut};
use std::time::{Duration, SystemTime};

/// 供 `#[serde(with = "kxed_duration")]` 序列化时长文本。
pub fn serialize<T, S>(value: &T, serializer: S) -> Result<S::Ok, S::Error>
where
    for<'a> Serde<&'a T>: Serialize,
    S: Serializer,
{
    Serde::from(value).serialize(serializer)
}

/// 供 `#[serde(with = "kxed_duration")]` 反序列化时长文本。
pub fn deserialize<'de, T, D>(deserializer: D) -> Result<T, D::Error>
where
    Serde<T>: Deserialize<'de>,
    D: Deserializer<'de>,
{
    Serde::deserialize(deserializer).map(Serde::into_inner)
}

/// 包装 `Duration` 或 `Option<Duration>` 以按时长文本执行 serde 编解码。
#[derive(Copy, Clone, Eq, Hash, PartialEq)]
pub struct Serde<T>(T);

impl<T> fmt::Debug for Serde<T>
where
    T: fmt::Debug,
{
    fn fmt(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        self.0.fmt(formatter)
    }
}

impl<T> Deref for Serde<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.0
    }
}

impl<T> DerefMut for Serde<T> {
    fn deref_mut(&mut self) -> &mut T {
        &mut self.0
    }
}

impl<T> Serde<T> {
    /// 取出被包装的内部值。
    pub fn into_inner(self) -> T {
        self.0
    }
}

impl<T> From<T> for Serde<T> {
    fn from(value: T) -> Self {
        Self(value)
    }
}

impl<'de> Deserialize<'de> for Serde<Duration> {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct Visitor;

        impl de::Visitor<'_> for Visitor {
            type Value = Duration;

            fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
                formatter.write_str("a duration such as 500ms or 1h 30m")
            }

            fn visit_str<E>(self, text: &str) -> Result<Duration, E>
            where
                E: de::Error,
            {
                parse_duration(text)
                    .map_err(|error| E::custom(format_args!("`{text}` is not a duration: {error}")))
            }
        }

        deserializer.deserialize_str(Visitor).map(Serde)
    }
}

impl<'de> Deserialize<'de> for Serde<Option<Duration>> {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        match Option::<Serde<Duration>>::deserialize(deserializer)? {
            Some(Serde(duration)) => Ok(Serde(Some(duration))),
            None => Ok(Serde(None)),
        }
    }
}

impl Serialize for Serde<&Duration> {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        format_duration(*self.0).to_string().serialize(serializer)
    }
}

impl Serialize for Serde<Duration> {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        Serde(&self.0).serialize(serializer)
    }
}

impl Serialize for Serde<&Option<Duration>> {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        match *self.0 {
            Some(duration) => serializer.serialize_some(&Serde(duration)),
            None => serializer.serialize_none(),
        }
    }
}

impl Serialize for Serde<Option<Duration>> {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        Serde(&self.0).serialize(serializer)
    }
}

/// 命令输出的时刻列：秒精度、UTC、`Z` 结尾，与配置里写的 RFC 3339 同一读法。
pub fn format_timestamp(at: SystemTime) -> String {
    format_rfc3339_seconds(at).to_string()
}

#[cfg(test)]
mod tests {
    use super::{format_timestamp, Serde};
    use serde::{Deserialize, Serialize};
    use std::time::{Duration, UNIX_EPOCH};

    #[derive(Debug, Deserialize, PartialEq, Serialize)]
    struct Fields {
        #[serde(with = "super")]
        span: Duration,
        #[serde(with = "super")]
        grace: Option<Duration>,
    }

    #[test]
    fn fields_round_trip_through_the_module_level_helpers() {
        let fields = Fields {
            span: Duration::new(9_420, 0),
            grace: None,
        };
        let json = serde_json::to_string(&fields).expect("serialize");
        assert_eq!(json, r#"{"span":"2h 37m","grace":null}"#);
        let back: Fields = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(back, fields);

        let some = Fields {
            span: Duration::new(0, 32_000_000),
            grace: Some(Duration::new(1_800, 0)),
        };
        let json = serde_json::to_string(&some).expect("serialize");
        assert_eq!(json, r#"{"span":"32ms","grace":"30m"}"#);
        let back: Fields = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(back, some);
    }

    #[test]
    fn field_type_serializes_to_the_text_it_parses_from() {
        let json = serde_json::to_string(&Serde(Some(Duration::new(90, 0)))).expect("serialize");
        assert_eq!(json, r#""1m 30s""#);
        let back: Serde<Option<Duration>> = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(back.into_inner(), Some(Duration::new(90, 0)));

        let none = serde_json::to_string(&Serde(None::<Duration>)).expect("serialize");
        assert_eq!(none, "null");
        let back: Serde<Option<Duration>> = serde_json::from_str(&none).expect("deserialize");
        assert_eq!(back.into_inner(), None);
    }

    #[test]
    fn malformed_text_names_the_value_it_could_not_read() {
        let error = serde_json::from_str::<Serde<Duration>>(r#""5x""#).expect_err("reject");
        assert!(
            error.to_string().contains("`5x` is not a duration"),
            "{error}"
        );
    }

    #[test]
    fn timestamps_render_utc_to_the_second() {
        let at = UNIX_EPOCH + Duration::new(1_790_000_000, 789_000_000);
        assert_eq!(format_timestamp(at), "2026-09-21T14:13:20Z");
        assert_eq!(format_timestamp(UNIX_EPOCH), "1970-01-01T00:00:00Z");
    }

    #[test]
    fn fnv1a64_matches_reference_vectors() {
        assert_eq!(crate::fnv1a64(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(crate::fnv1a64(b"a"), 0xaf63_dc4c_8601_ec8c);
        assert_eq!(crate::fnv1a64(b"foobar"), 0x8594_4171_f739_67e8);
    }
}
