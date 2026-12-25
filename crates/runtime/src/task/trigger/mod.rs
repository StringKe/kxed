use crate::task::TriggerError;
use std::borrow::Cow;
use std::str::FromStr;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

mod calendar;
mod compiled;
mod crontab;
mod dsl;
mod engine;
mod policy;
#[cfg(test)]
mod tests;
mod zone;

pub(crate) use compiled::CompiledCron;
use crontab::Weekdays;
use engine::Schedule;
pub use policy::{CronMisfire, CronOverlap};
use zone::CronZone;

const MAX_CRON_EXPRESSION_BYTES: usize = 1024;

/// 单次任务的触发方式：立即执行、绝对时刻执行或相对延时执行。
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

/// 指定绝对墙钟时刻的触发器。
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AtTrigger {
    when: SystemTime,
}

impl AtTrigger {
    pub const fn when(self) -> SystemTime {
        self.when
    }
}

/// 指定正相对延时的触发器。
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AfterTrigger {
    delay: Duration,
}

impl AfterTrigger {
    pub const fn delay(self) -> Duration {
        self.delay
    }
}

/// 已编译的 Cron 定时计划，支持 5/6/7 段表达式、可选 `CRON_TZ=` 时区前缀及漏触发与重叠策略。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CronSchedule {
    source: Arc<str>,
    zone: Option<CronZone>,
    body: usize,
    normalized: Arc<str>,
    schedule: Schedule,
    misfire: CronMisfire,
    overlap: CronOverlap,
}

impl CronSchedule {
    /// 6 与 7 字段的星期只收 `SUN`-`SAT` 名称：数字在 crontab 里 1 是周一，在 6/7 字段 cron 里 1 是周日。
    /// 缺省 [`CronMisfire::Latest`] 在停机恢复后只补最后一次，每期都要跑的计划用 `with_misfire(CronMisfire::CatchUp)` 逐个补跑。
    pub fn parse(expression: impl Into<Arc<str>>) -> Result<Self, TriggerError> {
        Self::parse_with(expression.into(), Weekdays::Named)
    }

    /// 读回 `normalized()` 给出的 7 字段形式，其中数字星期按引擎编号：1 是周日，7 是周六。
    /// serde 反序列化按 `parse` 判定，读不回这样构造的含数字星期的计划；应用自己保存时存 `normalized()`，再用本函数读回。
    pub fn parse_normalized(expression: impl Into<Arc<str>>) -> Result<Self, TriggerError> {
        let schedule = Self::parse_stored(expression)?;
        match schedule.source[schedule.body..].split_whitespace().count() {
            7 => Ok(schedule),
            fields => Err(TriggerError::CronSyntax(format!(
                "CronSchedule::parse_normalized reads the 7-field form returned by normalized(); got {fields} fields"
            ))),
        }
    }

    /// 已落库模板与跨进程 admission 携带的是规范化或字面展开形式，数字星期按引擎编号解释。
    pub(crate) fn parse_stored(expression: impl Into<Arc<str>>) -> Result<Self, TriggerError> {
        Self::parse_with(expression.into(), Weekdays::Engine)
    }

    fn parse_with(source: Arc<str>, weekdays: Weekdays) -> Result<Self, TriggerError> {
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
            [_, _, _, _, _, day_of_week] => {
                weekdays.check(day_of_week)?;
                format!("{expression} *")
            }
            [_, _, _, _, _, day_of_week, _] => {
                weekdays.check(day_of_week)?;
                expression.to_string()
            }
            _ => {
                return Err(TriggerError::CronFields {
                    fields: fields.len(),
                });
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
        let schedule = Schedule::parse(&engine)
            .map_err(|error| TriggerError::CronSyntax(error.to_string()))?;
        Ok(Self {
            source,
            zone,
            body,
            normalized: Arc::from(normalized),
            schedule,
            misfire: CronMisfire::default(),
            overlap: CronOverlap::default(),
        })
    }

    /// 持久模式下积压 occurrence 的处理方式；显式内存模式只接受缺省的 [`CronMisfire::Latest`]。
    #[must_use]
    pub fn with_misfire(mut self, misfire: CronMisfire) -> Self {
        self.misfire = misfire;
        self
    }

    /// 持久模式下上一次 occurrence 未结束时的处理方式；显式内存模式只接受缺省的 [`CronOverlap::Allow`]。
    #[must_use]
    pub fn with_overlap(mut self, overlap: CronOverlap) -> Self {
        self.overlap = overlap;
        self
    }

    pub fn misfire(&self) -> CronMisfire {
        self.misfire
    }

    pub fn overlap(&self) -> CronOverlap {
        self.overlap
    }

    /// 显式 `CatchUp` 下平均每分钟触发多于一次的计划，停机一夜恢复后会排出成千上万个 occurrence。
    pub(crate) fn catches_up_more_than_once_a_minute(&self) -> bool {
        self.catches_up_more_than_once_a_minute_after(jiff::Timestamp::now())
    }

    /// 数接下来一小时的触发次数：只比相邻两次会把每小时只在整点附近触发两次的计划误判成高频。
    fn catches_up_more_than_once_a_minute_after(&self, now: jiff::Timestamp) -> bool {
        if self.misfire != CronMisfire::CatchUp {
            return false;
        }
        let horizon = now
            .checked_add(jiff::SignedDuration::from_hours(1))
            .unwrap_or(now);
        self.compiled()
            .after(&now)
            .take_while(|at| *at <= horizon)
            .nth(60)
            .is_some()
    }

    pub(crate) fn has_policy(&self) -> bool {
        self.misfire != CronMisfire::default() || self.overlap != CronOverlap::default()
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

    /// 生成用于派生持久计划 `CronScheduleId` 的 7 段字面展开文本（5 段补首尾 `0` 与 `*`，6 段补末尾 `*`）。
    pub(crate) fn persisted_expression(&self) -> Cow<'_, str> {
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

    /// 生成持久模板存储形态：若触发集合与 7 段字面展开等价则保存字面展开形式，否则保留 5 段原文以在读取时按 crontab 星期规则换算。
    pub(crate) fn persisted(&self) -> Self {
        if self.zone.is_some() {
            return self.clone();
        }
        match self.literal_expansion() {
            Ok(literal) if literal.same_occurrences(self) => literal
                .with_misfire(self.misfire)
                .with_overlap(self.overlap),
            _ => self.clone(),
        }
    }

    // 时区相同且各字段展开后的取值集合相同即视为同一计划，`*/2` 与 `1,3,5,7` 这类写法不同但触发时刻相同。
    pub(crate) fn same_occurrences(&self, other: &Self) -> bool {
        self.zone == other.zone && self.compiled().same_occurrences(&other.compiled())
    }

    /// 将 `persisted_expression` 直接按引擎数字星期编号（1=周日..7=周六）解析得到的计划，用于匹配 format 2 模板记录。
    pub(crate) fn literal_expansion(&self) -> Result<Self, TriggerError> {
        Self::parse_stored(self.persisted_expression().into_owned())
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
        CompiledCron {
            schedule: self.schedule.clone(),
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

/// 只写表达式原文：misfire 与 overlap 不在 serde 形式里，读回后是缺省值。
impl serde::Serialize for CronSchedule {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_str(&self.source)
    }
}

/// 与 [`CronSchedule::parse`] 同一判定：经 [`CronSchedule::parse_normalized`] 构造、星期含数字的计划序列化后不能由这里读回，要按 `normalized()` 保存、用 `parse_normalized` 读回。
impl<'de> serde::Deserialize<'de> for CronSchedule {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let source = <String as serde::Deserialize>::deserialize(deserializer)?;
        Self::parse(source).map_err(serde::de::Error::custom)
    }
}

/// 持久模板里的计划是本 crate 写下的字面展开或 5 field 原文，按 `parse_stored` 读回。
pub(crate) fn deserialize_stored<'de, D>(deserializer: D) -> Result<CronSchedule, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let source = <String as serde::Deserialize>::deserialize(deserializer)?;
    CronSchedule::parse_stored(source).map_err(serde::de::Error::custom)
}
