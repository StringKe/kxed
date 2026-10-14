use crate::identity::text_serde::readable_as_text;
use std::fmt::{Display, Formatter};
use std::str::FromStr;

/// JSON、`Path` 与 `Query` 里是与 `Display` 相同的 32 位十六进制文本。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CronScheduleId([u8; 16]);

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(rename = "CronScheduleId")]
struct RawCronScheduleId([u8; 16]);

impl From<CronScheduleId> for RawCronScheduleId {
    fn from(id: CronScheduleId) -> Self {
        Self(id.0)
    }
}

impl From<RawCronScheduleId> for CronScheduleId {
    fn from(raw: RawCronScheduleId) -> Self {
        Self(raw.0)
    }
}

readable_as_text!(CronScheduleId, RawCronScheduleId);

impl CronScheduleId {
    pub const fn from_bytes(bytes: [u8; 16]) -> Self {
        Self(bytes)
    }

    pub const fn as_bytes(&self) -> &[u8; 16] {
        &self.0
    }
}

impl Display for CronScheduleId {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&const_hex::encode(self.0))
    }
}

impl FromStr for CronScheduleId {
    type Err = ParseCronScheduleIdError;

    /// `const_hex` 会剥掉 `0x` 前缀，长度前置校验把它挡在外面：id 的文本形式
    /// 只有裸 32 位十六进制一种。
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        (value.len() == 32)
            .then(|| const_hex::decode_to_array(value).ok())
            .flatten()
            .map(Self)
            .ok_or(ParseCronScheduleIdError)
    }
}

#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("CronScheduleId must be exactly 32 hexadecimal ASCII characters")]
pub struct ParseCronScheduleIdError;

/// JSON、`Path` 与 `Query` 里是与 `Display` 相同的 `<schedule id>:<到期毫秒>:<序号>` 文本。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CronOccurrenceId {
    schedule_id: CronScheduleId,
    scheduled_unix_millis: i64,
    sequence: u32,
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(rename = "CronOccurrenceId")]
struct RawCronOccurrenceId {
    schedule_id: CronScheduleId,
    scheduled_unix_millis: i64,
    sequence: u32,
}

impl From<CronOccurrenceId> for RawCronOccurrenceId {
    fn from(id: CronOccurrenceId) -> Self {
        Self {
            schedule_id: id.schedule_id,
            scheduled_unix_millis: id.scheduled_unix_millis,
            sequence: id.sequence,
        }
    }
}

impl From<RawCronOccurrenceId> for CronOccurrenceId {
    fn from(raw: RawCronOccurrenceId) -> Self {
        Self {
            schedule_id: raw.schedule_id,
            scheduled_unix_millis: raw.scheduled_unix_millis,
            sequence: raw.sequence,
        }
    }
}

readable_as_text!(CronOccurrenceId, RawCronOccurrenceId);

impl CronOccurrenceId {
    /// 存储层记录的 occurrence 以 schedule 与到期时刻定位，`sequence` 固定为 0。
    pub const fn new(schedule_id: CronScheduleId, scheduled_unix_millis: i64) -> Self {
        Self {
            schedule_id,
            scheduled_unix_millis,
            sequence: 0,
        }
    }

    pub const fn schedule_id(self) -> CronScheduleId {
        self.schedule_id
    }

    pub const fn scheduled_unix_millis(self) -> i64 {
        self.scheduled_unix_millis
    }

    pub const fn sequence(self) -> u32 {
        self.sequence
    }
}

impl Display for CronOccurrenceId {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "{}:{}:{}",
            self.schedule_id, self.scheduled_unix_millis, self.sequence
        )
    }
}

impl FromStr for CronOccurrenceId {
    type Err = ParseCronOccurrenceIdError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let mut parts = value.split(':');
        let schedule_id = parts
            .next()
            .ok_or(ParseCronOccurrenceIdError)?
            .parse()
            .map_err(|_| ParseCronOccurrenceIdError)?;
        let scheduled_unix_millis = parts
            .next()
            .ok_or(ParseCronOccurrenceIdError)?
            .parse()
            .map_err(|_| ParseCronOccurrenceIdError)?;
        let sequence = parts
            .next()
            .ok_or(ParseCronOccurrenceIdError)?
            .parse()
            .map_err(|_| ParseCronOccurrenceIdError)?;
        if parts.next().is_some() {
            return Err(ParseCronOccurrenceIdError);
        }
        Ok(Self {
            schedule_id,
            scheduled_unix_millis,
            sequence,
        })
    }
}

#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("CronOccurrenceId has an invalid representation")]
pub struct ParseCronOccurrenceIdError;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CronOccurrenceCursor {
    #[default]
    Start,
    After(CronOccurrenceId),
}
