use crate::TriggerError;
use cron::Schedule;
use std::borrow::Cow;
use std::str::FromStr;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

mod compiled;
mod crontab;
mod zone;

pub(crate) use compiled::CompiledCron;
use zone::CronZone;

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
    zone: Option<CronZone>,
    body: usize,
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
        let (zone, body) = zone::split(&source)?;
        let expression = &source[body..];
        let fields = expression.split_whitespace().collect::<Vec<_>>();
        let engine = match fields[..] {
            [minute, hour, day_of_month, month, day_of_week] => {
                crontab::normalize([minute, hour, day_of_month, month, day_of_week])?
            }
            [_, _, _, _, _, _] => format!("{expression} *"),
            [_, _, _, _, _, _, _] => expression.to_string(),
            _ => {
                return Err(TriggerError::CronFields {
                    fields: fields.len(),
                })
            }
        };
        let normalized = with_zone(zone.as_ref(), engine.clone());
        // 持久模板可能保存规范化形式并在读取时重新 parse，规范化后变长的表达式也必须在上限内。
        if normalized.len() > MAX_CRON_EXPRESSION_BYTES {
            return Err(TriggerError::CronTooLong {
                bytes: normalized.len(),
                limit: MAX_CRON_EXPRESSION_BYTES,
            });
        }
        Schedule::from_str(&engine).map_err(|error| TriggerError::CronSyntax(error.to_string()))?;
        Ok(Self {
            source,
            zone,
            body,
            normalized: Arc::from(normalized),
        })
    }

    pub fn as_str(&self) -> &str {
        &self.source
    }

    pub fn normalized(&self) -> &str {
        &self.normalized
    }

    /// `CRON_TZ=` 前缀给出的 IANA 时区规范名；没有前缀时按 UTC 解释，返回 `None`。
    pub fn time_zone(&self) -> Option<&str> {
        self.zone.as_ref().map(CronZone::name)
    }

    /// 持久计划 id 按星期换算前的字面展开派生，升级前落库的同一计划仍命中原 id。
    pub(crate) fn persisted_identity(&self) -> Cow<'_, str> {
        let expression = &self.source[self.body..];
        let expanded = match expression.split_whitespace().count() {
            5 => Cow::Owned(format!("0 {expression} *")),
            6 => Cow::Owned(format!("{expression} *")),
            _ => Cow::Borrowed(expression),
        };
        match &self.zone {
            None => expanded,
            Some(zone) => Cow::Owned(with_zone(Some(zone), expanded.into_owned())),
        }
    }

    /// 持久模板保存的形式：触发集合与字面展开一致时存字面展开，与换算前版本写入的字节相同；否则保留 5 field 原文，读取时按 crontab 换算。
    pub(crate) fn persisted(&self) -> Self {
        if self.zone.is_some() {
            return self.clone();
        }
        match self.literal_expansion() {
            Ok(literal) if literal.same_occurrences(self) => literal,
            _ => self.clone(),
        }
    }

    // 时区相同且各字段展开后的取值集合相同即视为同一计划，`*/2` 与 `1,3,5,7` 这类写法不同但触发时刻相同。
    pub(crate) fn same_occurrences(&self, other: &Self) -> bool {
        self.zone == other.zone
            && self
                .compiled()
                .schedule
                .timeunitspec_eq(&other.compiled().schedule)
    }

    /// 字面展开按引擎语义解释时的计划，即星期换算之前同一表达式落库的形式。
    pub(crate) fn literal_expansion(&self) -> Result<Self, TriggerError> {
        Self::parse(self.persisted_identity().into_owned())
    }

    /// 本计划是否是某个 5 field 表达式的字面展开，且该表达式按 crontab 换算后语义不同，二者共享持久 id。
    pub(crate) fn shadows_crontab(&self) -> bool {
        if self.zone.is_some() {
            return false;
        }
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

    pub(crate) fn compiled(&self) -> CompiledCron {
        let engine = match &self.zone {
            None => &self.normalized[..],
            Some(zone) => &self.normalized[zone::PREFIX.len() + zone.name().len() + 1..],
        };
        CompiledCron {
            schedule: Schedule::from_str(engine).expect("validated Cron schedule remains valid"),
            zone: self.zone.as_ref().map(|zone| zone.time_zone().clone()),
        }
    }
}

fn with_zone(zone: Option<&CronZone>, engine: String) -> String {
    match zone {
        None => engine,
        Some(zone) => format!("{}{} {engine}", zone::PREFIX, zone.name()),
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
