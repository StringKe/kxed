use super::blocked::BlockedChildren;
use super::claim::{graph_key, ChildPlacement};
use super::links::{GraphKey, TaskKey};
use super::{SqlTaskStore, TaskStoreError};
use crate::task::storage::sql::claim::WindowKey;
use sea_orm::sea_query::Query;
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use std::collections::{BTreeSet, HashMap};

pub(in crate::task::storage::sql) type Placements = HashMap<TaskKey, ChildPlacement>;

impl SqlTaskStore {
    /// 加锁前按单表常量键查询预筛整图并发配额与重排窗口，避免 `LIMIT` 被暂不可领的子任务占满（最终准入仍在锁住图行后复核）。
    /// 被挡住的序号范围写入 `blocked`，使同次领取的后续窗口在数据库侧直接跳过。
    pub(in crate::task::storage::sql) async fn admissible_window(
        &self,
        transaction: &DatabaseTransaction,
        window: &[WindowKey],
        blocked: &mut BlockedChildren,
    ) -> Result<(Vec<WindowKey>, Placements), TaskStoreError> {
        let tasks = window
            .iter()
            .map(|key| (key.id.clone(), key.incarnation.clone()))
            .collect::<Vec<_>>();
        let links = self.links_by_task(transaction, &tasks).await?;
        if links.is_empty() {
            return Ok((window.to_vec(), HashMap::new()));
        }
        let roots = links
            .iter()
            .map(|link| link.root)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>();
        let limits = self.graph_limits(transaction, &roots).await?;
        let limited = roots
            .into_iter()
            .filter(|root| limits.contains_key(root))
            .collect::<Vec<_>>();
        let windows = limited
            .iter()
            .map(|root| (*root, limits[root].1))
            .collect::<Vec<_>>();
        let summaries = self.child_frontiers(transaction, &windows, false).await?;
        for root in &limited {
            let (max_in_flight, reorder_window) = limits[root];
            let summary = summaries.get(root);
            let from_ordinal = if summary.is_some_and(|summary| summary.active >= max_in_flight) {
                Some(0)
            } else {
                summary.and_then(|summary| summary.first_pending?.checked_add(reorder_window))
            };
            blocked.update(*root, from_ordinal);
        }
        let links = links
            .into_iter()
            .map(|link| (link.task.clone(), link))
            .collect::<HashMap<_, _>>();
        let mut admissible = Vec::with_capacity(window.len());
        let mut placements = HashMap::with_capacity(links.len());
        for (key, task) in window.iter().zip(tasks) {
            let Some(link) = links.get(&task) else {
                admissible.push(key.clone());
                continue;
            };
            let placement = link.placement()?;
            if let Some(&(max_in_flight, reorder_window)) = limits.get(&link.root) {
                let summary = summaries.get(&link.root);
                let active = summary.map_or(0, |summary| summary.active);
                let first_pending = summary.and_then(|summary| summary.first_pending);
                if active >= max_in_flight
                    || first_pending.is_some_and(|first| {
                        u64::from(placement.ordinal) >= u64::from(first) + u64::from(reorder_window)
                    })
                {
                    continue;
                }
            }
            admissible.push(key.clone());
            placements.insert(task, placement);
        }
        Ok((admissible, placements))
    }

    async fn graph_limits(
        &self,
        transaction: &DatabaseTransaction,
        roots: &[GraphKey],
    ) -> Result<HashMap<GraphKey, (u32, u32)>, TaskStoreError> {
        let graphs = self.graphs_table();
        let query = Query::select()
            .columns(
                [
                    "root_id",
                    "root_incarnation",
                    "max_in_flight",
                    "reorder_window",
                ]
                .map(|column| (graphs.clone(), column)),
            )
            .from(graphs.clone())
            .cond_where(self.graph_keys(graphs, roots))
            .to_owned();
        let corrupt = |_| TaskStoreError::CorruptRecord;
        let mut limits = HashMap::with_capacity(roots.len());
        for row in transaction
            .query_all(&query)
            .await
            .map_err(|error| self.acquire_or_unavailable(error))?
        {
            let number = |name| {
                u32::try_from(row.try_get::<i64>("", name).map_err(corrupt)?)
                    .map_err(|_| TaskStoreError::CorruptRecord)
            };
            limits.insert(
                graph_key(&row)?,
                (number("max_in_flight")?, number("reorder_window")?),
            );
        }
        Ok(limits)
    }
}
