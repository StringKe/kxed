//! 已软删除的行：列表的删除状态筛选、回收站与恢复。恢复清空 `deleted_*` 并以同一操作者写 `updated_*`。归属、`bind` 与 `restrict` 条件照常生效。

use super::crud::key_condition;
use super::{DataScope, EntityKey, SeaOrmStore, StoreResult};
use crate::fly::ResourceError;
use crate::fly::ResourceErrorKind::{Invalid, NotFound};
use crate::sdui::{RecordPage, TableQuery, Viewer};
use sea_orm::{
    ActiveModelTrait, Condition, EntityTrait, IntoActiveModel, QueryFilter, TryIntoModel,
};
use serde::{Serialize, de::DeserializeOwned};

impl<E: EntityTrait> SeaOrmStore<E>
where
    E::Model: DeserializeOwned + Serialize + IntoActiveModel<E::ActiveModel> + Sync,
    E::ActiveModel: TryIntoModel<E::Model>,
    EntityKey<E>: Serialize,
{
    /// 已软删除的一页，查询能力与 `list` 相同：同一组 `ColumnRule`、分页模式与总数。
    pub async fn list_deleted(
        &self,
        viewer: &Viewer,
        query: &TableQuery,
    ) -> StoreResult<RecordPage> {
        let scope = self.resolve_deleted(viewer).await?;
        self.list_scoped(&self.db, viewer, scope.condition, query)
            .await
    }
}

impl<E: EntityTrait> SeaOrmStore<E> {
    /// 让 `list` 按筛选键 `key` 的取值决定可见范围：没有取值只列未删除，`only` 只列已删除，`all` 全部；
    /// 记录另带 `deleted_at`（null 即未删除，projection 自己写了同名字段时保留它的）。
    /// 能列表的人都能经地址栏用这个键，不要求回收站的 `Restore` 权限。写入与 `find` 仍只作用于未删除的行。
    pub fn with_deleted_filter(mut self, key: impl Into<String>) -> Self {
        self.deleted_filter = Some(key.into());
        self
    }

    pub(super) fn listed_visibility(&self, query: &TableQuery) -> StoreResult<Option<Condition>> {
        let value = self
            .deleted_filter
            .as_deref()
            .and_then(|key| query.filter(key));
        let Some(value) = value else {
            return self.visibility();
        };
        let deleted = self.deleted()?.ok_or_else(|| {
            ResourceError::failed("SeaOrmStore::with_deleted_filter needs an entity with deleted_* columns and SeaOrmStore::with_audit")
        })?;
        match value.as_str() {
            Some("") => self.visibility(),
            Some("only") => Ok(Some(deleted)),
            Some("all") => Ok(None),
            _ => Err(ResourceError::builtin(Invalid, "fly-error-filter-value").into()),
        }
    }

    /// 恢复一条已软删除的行；行不在回收站或在 scope 之外时返回 `NotFound`，重复恢复同样如此。
    pub async fn restore(&self, viewer: &Viewer, id: EntityKey<E>) -> StoreResult<()> {
        let scope = self.resolve_deleted(viewer).await?;
        let mut model = <E::ActiveModel as ActiveModelTrait>::default();
        self.stamp_restored(viewer, &mut model)?;
        let affected = E::update_many()
            .set(model)
            .filter(scope.condition)
            .filter(key_condition::<E>(id))
            .exec(&self.db)
            .await?
            .rows_affected;
        if affected == 0 {
            return Err(ResourceError::builtin(NotFound, "fly-record-not-found").into());
        }
        Ok(())
    }

    /// 与 `resolve` 同一个 scope 入口，可见条件换成 `deleted_at IS NOT NULL`；实体没有审计列时没有回收站。
    async fn resolve_deleted(&self, viewer: &Viewer) -> StoreResult<DataScope<E>> {
        let deleted = self.deleted()?.ok_or_else(|| {
            ResourceError::failed("SeaOrmStore::list_deleted and restore need an entity with deleted_* columns and SeaOrmStore::with_audit")
        })?;
        self.resolve_visible(viewer, Some(deleted)).await
    }
}
