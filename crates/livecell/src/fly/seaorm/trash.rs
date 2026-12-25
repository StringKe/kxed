//! 回收站：只读已软删除的行，恢复清空 `deleted_*` 并以同一操作者写 `updated_*`。归属、`bind` 与 `restrict` 条件照常生效。

use super::crud::key_condition;
use super::{DataScope, EntityKey, SeaOrmStore, StoreResult};
use crate::fly::ResourceError;
use crate::fly::ResourceErrorKind::NotFound;
use crate::sdui::{RecordPage, TableQuery, Viewer};
use sea_orm::{ActiveModelTrait, EntityTrait, IntoActiveModel, QueryFilter, TryIntoModel};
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
        let scope = (self.scope)(viewer.clone()).await?;
        Ok(scope.restrict(deleted))
    }
}
