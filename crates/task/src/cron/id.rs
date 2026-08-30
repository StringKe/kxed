use std::fmt::{Display, Formatter};
use std::str::FromStr;

#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub struct CronScheduleId([u8; 16]);

impl CronScheduleId {
    pub(crate) const fn from_bytes(bytes: [u8; 16]) -> Self {
        Self(bytes)
    }

    pub const fn as_bytes(&self) -> &[u8; 16] {
        &self.0
    }
}

impl Display for CronScheduleId {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        for byte in self.0 {
            write!(formatter, "{byte:02x}")?;
        }
        Ok(())
    }
}

impl FromStr for CronScheduleId {
    type Err = ParseCronScheduleIdError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        if value.len() != 32 || !value.is_ascii() {
            return Err(ParseCronScheduleIdError);
        }
        let mut bytes = [0_u8; 16];
        for (offset, byte) in bytes.iter_mut().enumerate() {
            let start = offset * 2;
            *byte = u8::from_str_radix(&value[start..start + 2], 16)
                .map_err(|_| ParseCronScheduleIdError)?;
        }
        Ok(Self(bytes))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ParseCronScheduleIdError;

impl Display for ParseCronScheduleIdError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("CronScheduleId must be exactly 32 hexadecimal ASCII characters")
    }
}

impl std::error::Error for ParseCronScheduleIdError {}

#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub struct CronOccurrenceId {
    schedule_id: CronScheduleId,
    scheduled_unix_millis: i64,
    sequence: u32,
}

impl CronOccurrenceId {
    pub(crate) const fn new(schedule_id: CronScheduleId, scheduled_unix_millis: i64) -> Self {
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ParseCronOccurrenceIdError;

impl Display for ParseCronOccurrenceIdError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("CronOccurrenceId has an invalid representation")
    }
}

impl std::error::Error for ParseCronOccurrenceIdError {}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CronOccurrenceCursor {
    #[default]
    Start,
    After(CronOccurrenceId),
}
