//! 批量动作的写入：缺省逐条各开一个事务，中途失败时前面写成的保留；`transactional()` 把整批放进一个事务，任一条失败整批回滚。

use super::error::commit;
use super::{EntityKey, SeaOrmStore, StoreError, StoreResult};
use crate::fly::{BulkReport, ResourceError, ResourceErrorKind};
use crate::sdui::Viewer;
use sea_orm::{EntityTrait, IntoActiveModel, TryIntoModel};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::Value;
use std::fmt;

/// [`SeaOrmStore::bulk`] 返回的一批写入，`update` 或 `delete` 执行。每条照常经 scope、审计与版本列的检查。
#[must_use = "a bulk write does nothing until update or delete runs it"]
pub struct BulkWrite<'a, E: EntityTrait> {
    store: &'a SeaOrmStore<E>,
    viewer: &'a Viewer,
    ids: Vec<EntityKey<E>>,
    transactional: bool,
}

impl<E: EntityTrait> SeaOrmStore<E> {
    /// 批量动作 `ActionTarget::Bulk(ids)` 的写入入口，ids 按给出的顺序处理。
    pub fn bulk<'a>(
        &'a self,
        viewer: &'a Viewer,
        ids: impl IntoIterator<Item = EntityKey<E>>,
    ) -> BulkWrite<'a, E> {
        BulkWrite {
            store: self,
            viewer,
            ids: ids.into_iter().collect(),
            transactional: false,
        }
    }
}

impl<E: EntityTrait> BulkWrite<'_, E> {
    /// 整批在一个事务里执行：scope 只解析一次，任一条返回错误时已写的行一起回滚，提交失败的分类同 `update`。
    pub fn transactional(mut self) -> Self {
        self.transactional = true;
        self
    }

    /// 逐条执行 [`SeaOrmStore::delete`] 的规则；审计实体是软删除。保留原始 `StoreError`（含 `StoreError::Database`）。
    pub async fn delete(self) -> StoreResult<()> {
        let Self {
            store,
            viewer,
            ids,
            transactional,
        } = self;
        if !transactional {
            for id in ids {
                store.delete(viewer, id).await?;
            }
            return Ok(());
        }
        let scope = store.resolve(viewer).await?;
        let transaction = store.begin().await?;
        for id in ids {
            store
                .delete_scoped(&transaction, viewer, scope.condition.clone(), id)
                .await?;
        }
        commit(transaction).await
    }

    /// 执行批量删除并在失败时附带真实逐条 [`BulkReport`]，供 Fly 批量动作直接向用户回报进度。
    pub async fn delete_with_report(self) -> Result<(), ResourceError> {
        let Self {
            store,
            viewer,
            ids,
            transactional,
        } = self;
        let total = ids.len();
        if !transactional {
            for (index, id) in ids.into_iter().enumerate() {
                let key = format_key(&id);
                if let Err(error) = store.delete(viewer, id).await {
                    return Err(stopped_error(error, index, key, total - index - 1));
                }
            }
            return Ok(());
        }
        let scope = store.resolve(viewer).await.map_err(ResourceError::from)?;
        let transaction = store.begin().await.map_err(ResourceError::from)?;
        for (index, id) in ids.into_iter().enumerate() {
            let key = format_key(&id);
            if let Err(error) = store
                .delete_scoped(&transaction, viewer, scope.condition.clone(), id)
                .await
            {
                return Err(rolled_back_at_error(error, key, total - index - 1));
            }
        }
        commit(transaction).await.map_err(commit_bulk_error)
    }
}

impl<E: EntityTrait> BulkWrite<'_, E>
where
    E::Model: DeserializeOwned + Serialize + IntoActiveModel<E::ActiveModel>,
    E::ActiveModel: TryIntoModel<E::Model>,
    EntityKey<E>: Clone,
{
    /// 逐条以同一份 `data` 执行 [`SeaOrmStore::update`] 的规则。保留原始 `StoreError`（含 `StoreError::Database`）。
    pub async fn update(self, data: &Value) -> StoreResult<()> {
        let Self {
            store,
            viewer,
            ids,
            transactional,
        } = self;
        if !transactional {
            for id in ids {
                store.update(viewer, id, data).await?;
            }
            return Ok(());
        }
        let scope = store.resolve(viewer).await?;
        let transaction = store.begin().await?;
        for id in ids {
            store
                .update_scoped(&transaction, viewer, &scope, id, data)
                .await?;
        }
        commit(transaction).await
    }

    /// 执行批量更新并在失败时附带真实逐条 [`BulkReport`]，供 Fly 批量动作直接向用户回报进度。
    pub async fn update_with_report(self, data: &Value) -> Result<(), ResourceError> {
        let Self {
            store,
            viewer,
            ids,
            transactional,
        } = self;
        let total = ids.len();
        if !transactional {
            for (index, id) in ids.into_iter().enumerate() {
                let key = format_key(&id);
                if let Err(error) = store.update(viewer, id, data).await {
                    return Err(stopped_error(error, index, key, total - index - 1));
                }
            }
            return Ok(());
        }
        let scope = store.resolve(viewer).await.map_err(ResourceError::from)?;
        let transaction = store.begin().await.map_err(ResourceError::from)?;
        for (index, id) in ids.into_iter().enumerate() {
            let key = format_key(&id);
            if let Err(error) = store
                .update_scoped(&transaction, viewer, &scope, id, data)
                .await
            {
                return Err(rolled_back_at_error(error, key, total - index - 1));
            }
        }
        commit(transaction).await.map_err(commit_bulk_error)
    }
}

fn stopped_error(
    error: StoreError,
    succeeded: usize,
    id: String,
    unattempted: usize,
) -> ResourceError {
    ResourceError::from(error).with_bulk_report(BulkReport::stopped_at(succeeded, id, unattempted))
}

fn rolled_back_at_error(error: StoreError, id: String, unattempted: usize) -> ResourceError {
    ResourceError::from(error).with_bulk_report(BulkReport::rolled_back_at(id, unattempted))
}

fn commit_bulk_error(error: StoreError) -> ResourceError {
    let resource = ResourceError::from(error);
    if resource.kind() == ResourceErrorKind::Unconfirmed {
        resource
    } else {
        resource.with_bulk_report(BulkReport::rolled_back())
    }
}

fn format_key<K: fmt::Debug>(id: &K) -> String {
    let raw = format!("{id:?}");
    raw.strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .map(str::to_owned)
        .unwrap_or(raw)
}
