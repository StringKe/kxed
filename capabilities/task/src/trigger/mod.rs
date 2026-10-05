use crate::TriggerError;
use cron::Schedule;
use std::borrow::Cow;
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
        // 持久模板可能保存规范化形式并在读取时重新 parse，规范化后变长的表达式也必须在上限内。
        if normalized.len() > MAX_CRON_EXPRESSION_BYTES {
            return Err(TriggerError::CronTooLong {
                bytes: normalized.len(),
                limit: MAX_CRON_EXPRESSION_BYTES,
            });
        }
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

    /// 持久计划 id 按星期换算前的字面展开派生，升级前落库的同一计划仍命中原 id。
    pub(crate) fn persisted_identity(&self) -> Cow<'_, str> {
        match self.source.split_whitespace().count() {
            5 => Cow::Owned(format!("0 {} *", self.source)),
            6 => Cow::Owned(format!("{} *", self.source)),
            _ => Cow::Borrowed(&self.source),
        }
    }

    /// 持久模板保存的形式：触发集合与字面展开一致时存字面展开，与换算前版本写入的字节相同；否则保留 5 field 原文，读取时按 crontab 换算。
    pub(crate) fn persisted(&self) -> Self {
        match self.literal_expansion() {
            Ok(literal) if literal.same_occurrences(self) => literal,
            _ => self.clone(),
        }
    }

    // 只比较各字段展开后的取值集合，`*/2` 与 `1,3,5,7` 这类写法不同但触发时刻相同的计划视为同一计划。
    pub(crate) fn same_occurrences(&self, other: &Self) -> bool {
        self.compiled().timeunitspec_eq(&other.compiled())
    }

    /// 字面展开按引擎语义解释时的计划，即星期换算之前同一表达式落库的形式。
    pub(crate) fn literal_expansion(&self) -> Result<Self, TriggerError> {
        Self::parse(self.persisted_identity().into_owned())
    }

    /// 本计划是否是某个 5 field 表达式的字面展开，且该表达式按 crontab 换算后语义不同，二者共享持久 id。
    pub(crate) fn shadows_crontab(&self) -> bool {
        let Some(crontab) = self
            .source
            .strip_prefix("0 ")
            .and_then(|rest| rest.strip_suffix(" *"))
        else {
            return false;
        };
        crontab.split_whitespace().count() == 5
            && Self::parse(crontab).is_ok_and(|parsed| !parsed.same_occurrences(self))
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
