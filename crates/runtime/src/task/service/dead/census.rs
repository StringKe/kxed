use super::TaskService;
use crate::task::storage::DeadCount;
use crate::task::TaskControlError;
use std::collections::BTreeMap;

/// 持久存储里一个声明（按 `name`）仍在保留期内的死信条数。
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct DeadCensus {
    pub name: String,
    pub dead: u64,
}

impl TaskService {
    /// 按声明统计死信，按名字升序。SQL 存储是一次聚合查询，经死信索引定位后逐行回表；Redis 存储按页逐条读死信记录。两者的耗时都随保留期内的死信数线性增长。
    /// 内存模式不产生死信，返回空列表。与 `backlog` 同受 `tasks.storage.startup_timeout` 约束，超过时返回 [`TaskControlError::Timeout`]。
    pub async fn dead_census(&self) -> Result<Vec<DeadCensus>, TaskControlError> {
        let Some(durable) = self.inner.durable.get() else {
            return Ok(Vec::new());
        };
        let counts = tokio::time::timeout(
            self.inner.settings.storage_startup_timeout,
            durable.store.dead_census(),
        )
        .await
        .map_err(|_| TaskControlError::Timeout)?
        .map_err(TaskControlError::Storage)?;
        Ok(fold(counts))
    }
}

/// 将相同声明名称下的多条死信计数折叠汇总为单行。
fn fold(counts: Vec<DeadCount>) -> Vec<DeadCensus> {
    let mut by_name = BTreeMap::<String, u64>::new();
    for count in counts {
        *by_name.entry(count.name).or_default() += count.dead;
    }
    by_name
        .into_iter()
        .map(|(name, dead)| DeadCensus { name, dead })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn count(key: u64, name: &str, version: u32, dead: u64) -> DeadCount {
        DeadCount {
            key,
            name: name.to_owned(),
            version,
            dead,
        }
    }

    #[test]
    fn versions_of_one_name_fold_into_one_row_sorted_by_name() {
        let census = fold(vec![
            count(40, "charge", 2, 3),
            count(41, "audit", 1, 1),
            count(40, "charge", 1, 2),
        ]);
        assert_eq!(
            census,
            vec![
                DeadCensus {
                    name: "audit".to_owned(),
                    dead: 1
                },
                DeadCensus {
                    name: "charge".to_owned(),
                    dead: 5
                },
            ]
        );
    }
}
