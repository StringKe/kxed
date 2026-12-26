use crate::task::storage::{Exclusive, ExclusivePolicy, TaskStoreError, Unique};
use crate::task::{CronMisfire, CronOverlap, UniqueConflict, UniquePolicy};
use serde::ser::SerializeTuple;
use std::time::Duration;

/// 定时模板落盘携带的唯一键声明，供触发与补跑还原与直接提交一致的 `Unique`。
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct StoredCronUnique {
    pub key: String,
    pub until_started: bool,
    pub period_ms: Option<u64>,
    pub replace: bool,
}

impl StoredCronUnique {
    pub fn from_unique(unique: &Unique) -> Self {
        Self {
            key: unique.key().to_owned(),
            until_started: unique.policy() == UniquePolicy::UntilStarted,
            period_ms: unique
                .period()
                .map(|period| u64::try_from(period.as_millis()).unwrap_or(u64::MAX)),
            replace: unique.conflict() == UniqueConflict::Replace,
        }
    }

    pub fn to_unique(&self) -> Result<Unique, TaskStoreError> {
        let policy = if self.until_started {
            UniquePolicy::UntilStarted
        } else {
            UniquePolicy::UntilFinished
        };
        let conflict = if self.replace {
            UniqueConflict::Replace
        } else {
            UniqueConflict::Keep
        };
        let period = self.period_ms.map(Duration::from_millis);
        Unique::new(self.key.clone(), policy)
            .and_then(|unique| unique.with_period(period))
            .map(|unique| unique.with_conflict(conflict))
            .map_err(|_| TaskStoreError::CorruptRecord)
    }
}

/// 模板尾部可选字段依次为名称、App 托管标记、`App::cron` 代次、misfire、overlap、互斥声明与唯一键声明；
/// 序列化仅写入至最后一个非缺省字段以保持缺省计划字节与内容派生 ID 稳定，反序列化对省略字段补零还原默认值。
#[derive(Clone, Default, PartialEq, Eq, serde::Deserialize)]
pub(super) struct Tail {
    pub name: Option<String>,
    pub managed: bool,
    pub generation: u64,
    pub misfire: u8,
    pub overlap: u8,
    pub exclusive: Option<(String, bool)>,
    pub unique: Option<StoredCronUnique>,
}

pub(super) const TAIL_FIELDS: usize = 7;

impl Tail {
    pub fn from_parts(
        schedule: &crate::task::CronSchedule,
        options: &crate::task::TaskOptions,
    ) -> Self {
        Self {
            misfire: schedule.misfire().wire(),
            overlap: schedule.overlap().wire(),
            exclusive: options
                .exclusive()
                .map(|exclusive| (exclusive.key().to_owned(), exclusive.skips())),
            unique: options.unique().map(StoredCronUnique::from_unique),
            ..Self::default()
        }
    }

    fn written(&self) -> usize {
        if self.unique.is_some() {
            7
        } else if self.exclusive.is_some() {
            6
        } else if self.overlap != 0 {
            5
        } else if self.misfire != 0 {
            4
        } else if self.generation != 0 {
            3
        } else if self.managed {
            2
        } else {
            usize::from(self.name.is_some())
        }
    }

    pub fn misfire(&self) -> Option<CronMisfire> {
        CronMisfire::from_wire(self.misfire)
    }

    pub fn overlap(&self) -> Option<CronOverlap> {
        CronOverlap::from_wire(self.overlap)
    }

    pub fn exclusive(&self) -> Result<Option<Exclusive>, TaskStoreError> {
        match &self.exclusive {
            Some((key, skip)) => {
                let policy = if *skip {
                    ExclusivePolicy::Skip
                } else {
                    ExclusivePolicy::Queue
                };
                Exclusive::new(key.clone(), policy)
                    .map(Some)
                    .map_err(|_| TaskStoreError::CorruptRecord)
            }
            None => Ok(None),
        }
    }

    pub fn unique(&self) -> Result<Option<Unique>, TaskStoreError> {
        self.unique
            .as_ref()
            .map(StoredCronUnique::to_unique)
            .transpose()
    }
}

impl serde::Serialize for Tail {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        let written = self.written();
        let mut tuple = serializer.serialize_tuple(written)?;
        if written >= 1 {
            tuple.serialize_element(&self.name)?;
        }
        if written >= 2 {
            tuple.serialize_element(&self.managed)?;
        }
        if written >= 3 {
            tuple.serialize_element(&self.generation)?;
        }
        if written >= 4 {
            tuple.serialize_element(&self.misfire)?;
        }
        if written >= 5 {
            tuple.serialize_element(&self.overlap)?;
        }
        if written >= 6 {
            tuple.serialize_element(&self.exclusive)?;
        }
        if written >= 7 {
            tuple.serialize_element(&self.unique)?;
        }
        tuple.end()
    }
}
