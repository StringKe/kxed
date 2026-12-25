use super::record::{corrupt, key_text};
use super::{RedisTaskStore, scripts};
use crate::task::storage::{
    DeadCount, ForeignFormatRecord, NameCount, StatusCount, StoredTask, StoredTaskType, TaskStore,
    TaskStoreError,
};
use crate::task::{TaskId, TaskStatus};
use serde::Deserialize;
use std::collections::BTreeMap;

/// ready 集合按 (声明, 优先级) 分开，优先级取值见 `common.lua` 的 `ready_key`。
pub(super) const PRIORITIES: [i8; 3] = [-1, 0, 1];
pub(super) const STATUS_PAGE: u64 = 512;
const DEAD_PAGE: u64 = 512;
/// 下标与 `common.lua` 的状态码一致：0 到 5 是未结束的状态。
const UNFINISHED: [TaskStatus; 6] = [
    TaskStatus::Scheduled,
    TaskStatus::Queued,
    TaskStatus::Running,
    TaskStatus::Mapping,
    TaskStatus::WaitingChildren,
    TaskStatus::Reducing,
];
/// 每页读回的计数：六个未结束状态，最后一个已到期的 `Scheduled`。
const BUCKETS: usize = UNFINISHED.len() + 1;

#[derive(Deserialize)]
pub(super) struct Declared {
    #[serde(with = "key_text")]
    pub(super) kind: u64,
    pub(super) name: String,
    pub(super) version: u32,
}

impl RedisTaskStore {
    /// 每个记录过的声明各数一次 ready 集合，不扫描键空间。
    pub(super) async fn census(&self) -> Result<Vec<NameCount>, TaskStoreError> {
        Ok(self
            .declarations()
            .await?
            .into_iter()
            .map(|(declared, pending, _)| NameCount {
                key: declared.kind,
                name: declared.name,
                version: declared.version,
                pending,
            })
            .collect())
    }

    /// 按分页逐条读取 ready 集合记录以统计各状态数量（单页耗时与总积压无关）；翻页期间记录仍在流转，返回近似快照。
    pub(super) async fn census_by_status(&self) -> Result<Vec<StatusCount>, TaskStoreError> {
        let mut counts = Vec::new();
        for (declared, _, hash) in self.declarations().await? {
            let mut totals = [0_u64; BUCKETS];
            for priority in PRIORITIES {
                self.count_states(&hash, priority, &mut totals).await?;
            }
            let due = totals[UNFINISHED.len()];
            for (status, records) in UNFINISHED.into_iter().zip(totals) {
                if records > 0 {
                    counts.push(StatusCount {
                        key: declared.kind,
                        name: declared.name.clone(),
                        version: declared.version,
                        status,
                        records,
                        due: if status == TaskStatus::Scheduled {
                            due
                        } else {
                            0
                        },
                    });
                }
            }
        }
        Ok(counts)
    }

    async fn count_states(
        &self,
        hash: &str,
        priority: i8,
        totals: &mut [u64; BUCKETS],
    ) -> Result<(), TaskStoreError> {
        let mut start = 0;
        loop {
            let request = serde_json::json!({ "declaration": hash, "priority": priority, "start": start, "count": STATUS_PAGE, "due_skew": self.due_skew() });
            let (page, read): (Vec<u64>, u64) = self
                .eval(&scripts::TASKS, "census_states", request, &[])
                .await?
                .convert()
                .map_err(corrupt)?;
            if page.len() != totals.len() {
                return Err(TaskStoreError::CorruptRecord);
            }
            for (total, records) in totals.iter_mut().zip(page) {
                *total += records;
            }
            if read < STATUS_PAGE {
                return Ok(());
            }
            start += STATUS_PAGE;
        }
    }

    /// 死信集合按排名分页逐条读记录，与 `list_dead` 同样排除已过保留期的；页与页之间死信仍在流转，计数是近似快照。
    pub(super) async fn census_dead(&self) -> Result<Vec<DeadCount>, TaskStoreError> {
        let mut counts = BTreeMap::<(u64, String, u32), u64>::new();
        let mut start = 0;
        loop {
            let request = serde_json::json!({ "start": start, "count": DEAD_PAGE });
            let (rows, read): (Vec<(String, String, u32, u64)>, u64) = self
                .eval(&scripts::DEAD, "census", request, &[])
                .await?
                .convert()
                .map_err(corrupt)?;
            for (kind, name, version, dead) in rows {
                let kind = kind.parse().map_err(corrupt)?;
                *counts.entry((kind, name, version)).or_default() += dead;
            }
            if read < DEAD_PAGE {
                break;
            }
            start += DEAD_PAGE;
        }
        Ok(counts
            .into_iter()
            .map(|((key, name, version), dead)| DeadCount {
                key,
                name,
                version,
                dead,
            })
            .collect())
    }

    /// 与 `census_by_status` 同样逐页读 ready 集合，凑满 `limit` 条即停；页与页之间记录仍在流转，结果是近似快照。
    pub(super) async fn foreign_records(
        &self,
        readable: &[u8],
        limit: usize,
    ) -> Result<Vec<ForeignFormatRecord>, TaskStoreError> {
        let mut found = Vec::new();
        for (declared, _, hash) in self.declarations().await? {
            for priority in PRIORITIES {
                let mut start = 0;
                while found.len() < limit {
                    let request = serde_json::json!({ "declaration": hash, "priority": priority, "start": start, "count": STATUS_PAGE, "readable": readable });
                    let (page, read): (Vec<(String, u64, u64)>, u64) = self
                        .eval(&scripts::TASKS, "foreign_formats", request, &[])
                        .await?
                        .convert()
                        .map_err(corrupt)?;
                    for (id, state, format) in page {
                        found.push(ForeignFormatRecord {
                            id: id.parse().map_err(corrupt)?,
                            task_type: StoredTaskType {
                                kind: declared.kind,
                                name: declared.name.clone(),
                                version: declared.version,
                            },
                            status: *usize::try_from(state)
                                .ok()
                                .and_then(|state| UNFINISHED.get(state))
                                .ok_or(TaskStoreError::CorruptRecord)?,
                            format: u8::try_from(format).map_err(corrupt)?,
                        });
                    }
                    if read < STATUS_PAGE {
                        break;
                    }
                    start += STATUS_PAGE;
                }
            }
        }
        found.truncate(limit);
        Ok(found)
    }

    /// 名为 `name` 的各版本声明逐页读 ready 集合里未结束的 id，再逐条读回记录，凑满 `limit` 条即停；同样是近似快照。
    pub(super) async fn unfinished_records(
        &self,
        name: String,
        limit: usize,
    ) -> Result<Vec<StoredTask>, TaskStoreError> {
        let mut ids = Vec::new();
        for (declared, _, hash) in self.declarations().await? {
            if declared.name != name {
                continue;
            }
            for priority in PRIORITIES {
                let mut start = 0;
                while ids.len() < limit {
                    let request = serde_json::json!({ "declaration": hash, "priority": priority, "start": start, "count": STATUS_PAGE });
                    let (page, read): (Vec<String>, u64) = self
                        .eval(&scripts::TASKS, "unfinished", request, &[])
                        .await?
                        .convert()
                        .map_err(corrupt)?;
                    for id in page {
                        ids.push(id.parse::<TaskId>().map_err(corrupt)?);
                    }
                    if read < STATUS_PAGE {
                        break;
                    }
                    start += STATUS_PAGE;
                }
            }
        }
        ids.truncate(limit);
        let mut records = Vec::with_capacity(ids.len());
        let mut skipped = 0_usize;
        for id in ids {
            match TaskStore::get(self, id).await {
                Ok(Some(record)) => records.push(record),
                Ok(None) => {}
                Err(TaskStoreError::CorruptRecord) => skipped += 1,
                Err(error) => return Err(error),
            }
        }
        if skipped > 0 {
            tracing::warn!(
                skipped,
                "unfinished Task records this binary cannot read were skipped while listing them by name"
            );
        }
        Ok(records)
    }

    /// 有未结束记录的声明：声明本身、ready 集合的总条数与 ready 键用的声明哈希。
    pub(super) async fn declarations(
        &self,
    ) -> Result<Vec<(Declared, u64, String)>, TaskStoreError> {
        let rows: Vec<(String, u64, String)> = self
            .eval(&scripts::TASKS, "census", serde_json::json!({}), &[])
            .await?
            .convert()
            .map_err(corrupt)?;
        rows.into_iter()
            .map(|(declared, pending, hash)| {
                let declared: Declared = serde_json::from_str(&declared).map_err(corrupt)?;
                Ok((declared, pending, hash))
            })
            .collect()
    }
}
