use crate::TriggerError;
use cron::Schedule;
use std::str::FromStr;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

mod crontab;

const MAX_CRON_EXPRESSION_BYTES: usize = 1024;

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum InstanceTrigger {
    Now,
    At(AtTrigger),
    After(AfterTrigger),
}

impl InstanceTrigger {
    pub const fn at(when: SystemTime) -> Self {
        Self::At(AtTrigger { when })
    }

    pub fn after(delay: Duration) -> Result<Self, TriggerError> {
        if delay.is_zero() {
            return Err(TriggerError::ZeroDelay);
        }
        Ok(Self::After(AfterTrigger { delay }))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AtTrigger {
    when: SystemTime,
}

impl AtTrigger {
    pub const fn when(self) -> SystemTime {
        self.when
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AfterTrigger {
    delay: Duration,
}

impl AfterTrigger {
    pub const fn delay(self) -> Duration {
        self.delay
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CronSchedule {
    source: Arc<str>,
    normalized: Arc<str>,
}

impl CronSchedule {
    pub fn parse(expression: impl Into<Arc<str>>) -> Result<Self, TriggerError> {
        let source = expression.into();
        if source.len() > MAX_CRON_EXPRESSION_BYTES {
            return Err(TriggerError::CronTooLong {
                bytes: source.len(),
                limit: MAX_CRON_EXPRESSION_BYTES,
            });
        }
        let fields = source.split_whitespace().collect::<Vec<_>>();
        let normalized = match fields[..] {
            [minute, hour, day_of_month, month, day_of_week] => {
                crontab::normalize([minute, hour, day_of_month, month, day_of_week])?
            }
            [_, _, _, _, _, _] => format!("{source} *"),
            [_, _, _, _, _, _, _] => source.to_string(),
            _ => {
                return Err(TriggerError::CronFields {
                    fields: fields.len(),
                })
            }
        };
        Schedule::from_str(&normalized)
            .map_err(|error| TriggerError::CronSyntax(error.to_string()))?;
        Ok(Self {
            source,
            normalized: Arc::from(normalized),
        })
    }

    pub fn as_str(&self) -> &str {
        &self.source
    }

    pub fn normalized(&self) -> &str {
        &self.normalized
    }

    pub(crate) fn compiled(&self) -> Schedule {
        Schedule::from_str(&self.normalized).expect("validated Cron schedule remains valid")
    }
}

impl FromStr for CronSchedule {
    type Err = TriggerError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::parse(value)
    }
}

impl serde::Serialize for CronSchedule {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_str(&self.source)
    }
}

impl<'de> serde::Deserialize<'de> for CronSchedule {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let source = <String as serde::Deserialize>::deserialize(deserializer)?;
        Self::parse(source).map_err(serde::de::Error::custom)
    }
}
