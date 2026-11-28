use super::impl_timestamp;
use crate as sea_orm;
use crate::sea_query::{Nullable, ValueType, ValueTypeErr};
use crate::{
    ActiveValue, ColIdx, DbErr, IntoActiveValue, QueryResult, TryGetError, TryGetable, Value,
    prelude::TimeDateTimeWithTimeZone,
};
use std::ops::{Deref, DerefMut, Sub};
use time::error::{ComponentRange, Parse};
use time::format_description::well_known::Rfc3339;
use time::parsing::Parsable;

/// kxed patch：`time` 的 `OffsetDateTime` 默认 serde 是 9 元组，`serde-human-readable` 又写成空格分隔加 `+00:00:00`，
/// 都不是对外的 RFC 3339 文本。这个 newtype 固定走 RFC 3339，列类型与绑定值仍由内层 `OffsetDateTime` 决定。
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DateTimeUtc(pub TimeDateTimeWithTimeZone);

impl Deref for DateTimeUtc {
    type Target = TimeDateTimeWithTimeZone;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl DerefMut for DateTimeUtc {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl Sub for DateTimeUtc {
    type Output = time::Duration;

    fn sub(self, rhs: Self) -> time::Duration {
        self.0 - rhs.0
    }
}

impl Sub<time::Duration> for DateTimeUtc {
    type Output = Self;

    fn sub(self, rhs: time::Duration) -> Self {
        Self(self.0 - rhs)
    }
}

impl Sub<std::time::Duration> for DateTimeUtc {
    type Output = Self;

    fn sub(self, rhs: std::time::Duration) -> Self {
        Self(self.0 - rhs)
    }
}

impl Sub<DateTimeUtc> for TimeDateTimeWithTimeZone {
    type Output = time::Duration;

    fn sub(self, rhs: DateTimeUtc) -> time::Duration {
        self - rhs.0
    }
}

impl std::fmt::Display for DateTimeUtc {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.to_rfc3339_auto_si())
    }
}

impl From<TimeDateTimeWithTimeZone> for DateTimeUtc {
    fn from(value: TimeDateTimeWithTimeZone) -> Self {
        Self(value)
    }
}

impl From<DateTimeUtc> for TimeDateTimeWithTimeZone {
    fn from(value: DateTimeUtc) -> Self {
        value.0
    }
}

const WHOLE: &[time::format_description::BorrowedFormatItem<'static>] =
    time::macros::format_description!("[year]-[month]-[day]T[hour]:[minute]:[second]+00:00");
const MILLIS: &[time::format_description::BorrowedFormatItem<'static>] = time::macros::format_description!(
    "[year]-[month]-[day]T[hour]:[minute]:[second].[subsecond digits:3]+00:00"
);
const MICROS: &[time::format_description::BorrowedFormatItem<'static>] = time::macros::format_description!(
    "[year]-[month]-[day]T[hour]:[minute]:[second].[subsecond digits:6]+00:00"
);
const NANOS: &[time::format_description::BorrowedFormatItem<'static>] = time::macros::format_description!(
    "[year]-[month]-[day]T[hour]:[minute]:[second].[subsecond digits:9]+00:00"
);

impl DateTimeUtc {
    /// The Unix epoch.
    pub const UNIX_EPOCH: Self = Self(TimeDateTimeWithTimeZone::UNIX_EPOCH);

    /// The current time in UTC.
    pub fn now_utc() -> Self {
        Self(TimeDateTimeWithTimeZone::now_utc())
    }

    /// Build from a Unix timestamp in nanoseconds; out-of-range input is rejected.
    pub fn from_unix_timestamp_nanos(nanos: i128) -> Result<Self, ComponentRange> {
        TimeDateTimeWithTimeZone::from_unix_timestamp_nanos(nanos).map(Self)
    }

    /// Parse `input` with `description`.
    pub fn parse(input: &str, description: &(impl Parsable + ?Sized)) -> Result<Self, Parse> {
        TimeDateTimeWithTimeZone::parse(input, description).map(Self)
    }

    /// SQLite 时刻列是按字典序比较的 TEXT：`Z`(0x5A) 排在 `.`(0x2E) 之后，`Rfc3339` 去掉小数尾零会让整秒
    /// 落到同一秒的小数秒之后。固定 chrono `AutoSi` 的写法，零偏移写 `+00:00`，与绑定值、迁移默认值逐字一致。
    pub fn to_rfc3339_auto_si(self) -> String {
        let utc = self.0.to_offset(time::UtcOffset::UTC);
        let nanos = utc.nanosecond();
        let format = if nanos == 0 {
            WHOLE
        } else if nanos.is_multiple_of(1_000_000) {
            MILLIS
        } else if nanos.is_multiple_of(1_000) {
            MICROS
        } else {
            NANOS
        };
        utc.format(format).unwrap_or_default()
    }
}

impl From<DateTimeUtc> for Value {
    fn from(source: DateTimeUtc) -> Self {
        source.0.into()
    }
}

impl TryGetable for DateTimeUtc {
    fn try_get_by<I: ColIdx>(res: &QueryResult, idx: I) -> Result<Self, TryGetError> {
        TimeDateTimeWithTimeZone::try_get_by(res, idx).map(Self)
    }
}

impl ValueType for DateTimeUtc {
    fn try_from(value: Value) -> Result<Self, ValueTypeErr> {
        <TimeDateTimeWithTimeZone as ValueType>::try_from(value).map(Self)
    }

    fn type_name() -> String {
        stringify!(DateTimeUtc).to_owned()
    }

    fn array_type() -> crate::sea_query::ArrayType {
        TimeDateTimeWithTimeZone::array_type()
    }

    fn column_type() -> crate::sea_query::ColumnType {
        TimeDateTimeWithTimeZone::column_type()
    }
}

impl Nullable for DateTimeUtc {
    fn null() -> Value {
        TimeDateTimeWithTimeZone::null()
    }
}

impl IntoActiveValue<DateTimeUtc> for DateTimeUtc {
    fn into_active_value(self) -> ActiveValue<DateTimeUtc> {
        ActiveValue::Set(self)
    }
}

#[cfg(feature = "serde")]
impl serde::Serialize for DateTimeUtc {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_str(&self.to_rfc3339_auto_si())
    }
}

#[cfg(feature = "serde")]
impl<'de> serde::Deserialize<'de> for DateTimeUtc {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let text = <String as serde::Deserialize>::deserialize(deserializer)?;
        Self::parse(&text, &Rfc3339).map_err(serde::de::Error::custom)
    }
}

/// An `OffsetDateTime` stored as a Unix timestamp (seconds) `i64` in the database.
#[derive(derive_more::Debug, Copy, Clone, PartialEq, Eq, Hash)]
#[debug("{_0:?}")]
pub struct TimeUnixTimestamp(pub TimeDateTimeWithTimeZone);

/// An `OffsetDateTime` stored as a Unix timestamp in milliseconds (`i64`) in the database.
#[derive(derive_more::Debug, Copy, Clone, PartialEq, Eq, Hash)]
#[debug("{_0:?}")]
pub struct TimeUnixTimestampMillis(pub TimeDateTimeWithTimeZone);

impl_timestamp!(
    TimeUnixTimestamp,
    TimeDateTimeWithTimeZone,
    from_timestamp,
    to_timestamp
);
super::impl_serde_with_i64!(TimeUnixTimestamp, from_timestamp, to_timestamp);

impl_timestamp!(
    TimeUnixTimestampMillis,
    TimeDateTimeWithTimeZone,
    from_timestamp_millis,
    to_timestamp_millis
);
super::impl_serde_with_i64!(
    TimeUnixTimestampMillis,
    from_timestamp_millis,
    to_timestamp_millis
);

fn from_timestamp(ts: i64) -> Option<TimeUnixTimestamp> {
    TimeDateTimeWithTimeZone::from_unix_timestamp(ts)
        .ok()
        .map(TimeUnixTimestamp)
}

fn to_timestamp(ts: TimeUnixTimestamp) -> i64 {
    ts.0.unix_timestamp()
}

fn from_timestamp_millis(ts: i64) -> Option<TimeUnixTimestampMillis> {
    TimeDateTimeWithTimeZone::from_unix_timestamp_nanos(ts as i128 * 1_000_000)
        .ok()
        .map(TimeUnixTimestampMillis)
}

fn to_timestamp_millis(ts: TimeUnixTimestampMillis) -> i64 {
    (ts.0.unix_timestamp_nanos() / 1_000_000) as i64
}
