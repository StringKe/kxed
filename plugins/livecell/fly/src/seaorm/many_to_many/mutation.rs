use super::{Context, ManyToMany};
use crate::seaorm::{
    crud::key_condition, error::commit_failure, record_key, EntityKey, RecordKey, StoreResult,
};
use crate::ResourceError;
use kxed_livecell_sdui::Viewer;
use sea_orm::{
    sea_query::LockType, ActiveModelTrait, ActiveValue, EntityTrait, IntoActiveModel, Iterable,
    ModelTrait, QueryFilter, QuerySelect, TryIntoModel,
};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::Value;

impl<O: EntityTrait, R: EntityTrait, J: EntityTrait> ManyToMany<O, R, J>
where
    R::Model: DeserializeOwned + Serialize + IntoActiveModel<R::ActiveModel> + Sync,
    R::ActiveModel: TryIntoModel<R::Model>,
    J::Model: DeserializeOwned + Serialize + IntoActiveModel<J::ActiveModel> + Sync,
    J::ActiveModel: TryIntoModel<J::Model>,
    EntityKey<R>: Clone,
    EntityKey<J>: Clone,
{
    pub async fn attach(
        &self,
        viewer: &Viewer,
        owner: EntityKey<O>,
        id: EntityKey<R>,
        pivot: &Value,
    ) -> StoreResult<RecordKey<EntityKey<J>>> {
        // 父写锁让不存在的关联也有串行接纳点，避免代理主键中间表重复插入。
        let mut context = self.context(viewer, owner, LockType::Update).await?;
        let target = self.target(&context, id, LockType::Share).await?;
        self.bind_target(&mut context, &target);
        let id = if let Some(existing) = self.link(&context, LockType::Share).await? {
            let input = self
                .links
                .related
                .input(pivot, &context.pivot_scope, true)?;
            for column in J::Column::iter() {
                match input.get(column) {
                    ActiveValue::Set(value) | ActiveValue::Unchanged(value)
                        if existing.get(column) != value =>
                    {
                        return Err(ResourceError::conflict(
                            "Relation already exists with different pivot values",
                        )
                        .into());
                    }
                    _ => {}
                }
            }
            record_key::<J>(&existing)
        } else if let Some(restored) = self.restore(viewer, &context, pivot).await? {
            restored
        } else {
            self.links
                .related
                .insert_scoped(&context.db, viewer, &context.pivot_scope, pivot)
                .await?
        };
        context.db.commit().await.map_err(commit_failure)?;
        Ok(id)
    }

    /// 重新 attach 复用软删除的中间行，保留 `created_*`，避免与唯一索引或复合主键冲突。
    async fn restore(
        &self,
        viewer: &Viewer,
        context: &Context<R, J>,
        pivot: &Value,
    ) -> StoreResult<Option<RecordKey<EntityKey<J>>>> {
        let pivots = &self.links.related;
        let Some(deleted) = pivots.deleted()? else {
            return Ok(None);
        };
        let Some(row) = J::find()
            .filter(context.pair.clone())
            .filter(deleted.clone())
            .lock_exclusive()
            .one(&context.db)
            .await?
        else {
            return Ok(None);
        };
        let key = record_key::<J>(&row);
        let mut model = pivots.input(pivot, &context.pivot_scope, true)?;
        pivots.stamp_restored(viewer, &mut model)?;
        J::update_many()
            .set(model)
            .filter(key_condition::<J>(key.0.clone()))
            .filter(deleted)
            .exec(&context.db)
            .await?;
        // 恢复后的行必须落在当前 scope 内，否则整个事务回滚。
        J::find_by_id(key.0.clone())
            .filter(context.pivot_scope.condition.clone())
            .one(&context.db)
            .await?
            .ok_or_else(|| ResourceError::not_found("Relation not found"))?;
        Ok(Some(key))
    }

    pub async fn create(
        &self,
        viewer: &Viewer,
        owner: EntityKey<O>,
        data: &Value,
        pivot: &Value,
    ) -> StoreResult<RecordKey<EntityKey<R>>> {
        let mut context = self.context(viewer, owner, LockType::Update).await?;
        let id = self
            .related
            .insert_scoped(&context.db, viewer, &context.related_scope, data)
            .await?;
        let target = self.target(&context, id.0.clone(), LockType::Share).await?;
        self.bind_target(&mut context, &target);
        self.links
            .related
            .insert_scoped(&context.db, viewer, &context.pivot_scope, pivot)
            .await?;
        context.db.commit().await.map_err(commit_failure)?;
        Ok(id)
    }

    pub async fn update(
        &self,
        viewer: &Viewer,
        owner: EntityKey<O>,
        id: EntityKey<R>,
        data: &Value,
        pivot: &Value,
    ) -> StoreResult<()> {
        let mut context = self.context(viewer, owner, LockType::Share).await?;
        let target = self.target(&context, id.clone(), LockType::Update).await?;
        self.bind_target(&mut context, &target);
        let link = self
            .link(&context, LockType::Update)
            .await?
            .ok_or_else(|| ResourceError::not_found("Relation not found"))?;
        self.related
            .update_scoped(&context.db, viewer, &context.related_scope, id, data)
            .await?;
        self.links
            .related
            .update_scoped(
                &context.db,
                viewer,
                &context.pivot_scope,
                record_key::<J>(&link).0,
                pivot,
            )
            .await?;
        context.db.commit().await.map_err(commit_failure)?;
        Ok(())
    }

    pub async fn update_pivot(
        &self,
        viewer: &Viewer,
        owner: EntityKey<O>,
        id: EntityKey<R>,
        pivot: &Value,
    ) -> StoreResult<()> {
        let mut context = self.context(viewer, owner, LockType::Share).await?;
        let target = self.target(&context, id, LockType::Share).await?;
        self.bind_target(&mut context, &target);
        let link = self
            .link(&context, LockType::Update)
            .await?
            .ok_or_else(|| ResourceError::not_found("Relation not found"))?;
        self.links
            .related
            .update_scoped(
                &context.db,
                viewer,
                &context.pivot_scope,
                record_key::<J>(&link).0,
                pivot,
            )
            .await?;
        context.db.commit().await.map_err(commit_failure)?;
        Ok(())
    }

    pub async fn delete(
        &self,
        viewer: &Viewer,
        owner: EntityKey<O>,
        id: EntityKey<R>,
    ) -> StoreResult<()> {
        let mut context = self.context(viewer, owner, LockType::Share).await?;
        let target = self.target(&context, id.clone(), LockType::Update).await?;
        self.bind_target(&mut context, &target);
        let link = self
            .link(&context, LockType::Update)
            .await?
            .ok_or_else(|| ResourceError::not_found("Relation not found"))?;
        let pivots = &self.links.related;
        let condition = context.pivot_scope.condition;
        let link = record_key::<J>(&link).0;
        // 目标被物理删除时，软删除留下的中间行仍以外键引用它，会挡住本次删除。
        if self.related.deleted()?.is_none() {
            pivots.purge_scoped(&context.db, condition, link).await?;
        } else {
            pivots
                .delete_scoped(&context.db, viewer, condition, link)
                .await?;
        }
        self.related
            .delete_scoped(&context.db, viewer, context.related_scope.condition, id)
            .await?;
        context.db.commit().await.map_err(commit_failure)?;
        Ok(())
    }
}
