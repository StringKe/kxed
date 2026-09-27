use std::fmt::{Display, Formatter};
use std::str::FromStr;

#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub struct CronScheduleId([u8; 16]);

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

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("CronScheduleId must be exactly 32 hexadecimal ASCII characters")]
pub struct ParseCronScheduleIdError;

#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub struct CronOccurrenceId {
    schedule_id: CronScheduleId,
    scheduled_unix_millis: i64,
    sequence: u32,
}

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

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("CronOccurrenceId has an invalid representation")]
pub struct ParseCronOccurrenceIdError;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CronOccurrenceCursor {
    #[default]
    Start,
    After(CronOccurrenceId),
}
