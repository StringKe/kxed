use super::ManyToMany;
use crate::seaorm::{record_key, EntityKey, RecordKey, StoreResult};
use crate::ResourceError;
use kxed_livecell_sdui::Viewer;
use sea_orm::{
    sea_query::LockType, ActiveModelTrait, ActiveValue, EntityTrait, IntoActiveModel, Iterable,
    ModelTrait, TryIntoModel,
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
        let target = self.target(&context, id).await?;
        self.bind_target(&mut context, &target);
        let id = if let Some(existing) = self.link(&context).await? {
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
        } else {
            self.links
                .related
                .insert_scoped(&context.db, &context.pivot_scope, pivot)
                .await?
        };
        context.db.commit().await?;
        Ok(id)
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
            .insert_scoped(&context.db, &context.related_scope, data)
            .await?;
        let target = self.target(&context, id.0.clone()).await?;
        self.bind_target(&mut context, &target);
        self.links
            .related
            .insert_scoped(&context.db, &context.pivot_scope, pivot)
            .await?;
        context.db.commit().await?;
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
        let target = self.target(&context, id.clone()).await?;
        self.bind_target(&mut context, &target);
        let link = self
            .link(&context)
            .await?
            .ok_or_else(|| ResourceError::not_found("Relation not found"))?;
        self.related
            .update_scoped(&context.db, &context.related_scope, id, data)
            .await?;
        self.links
            .related
            .update_scoped(
                &context.db,
                &context.pivot_scope,
                record_key::<J>(&link).0,
                pivot,
            )
            .await?;
        context.db.commit().await?;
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
        let target = self.target(&context, id).await?;
        self.bind_target(&mut context, &target);
        let link = self
            .link(&context)
            .await?
            .ok_or_else(|| ResourceError::not_found("Relation not found"))?;
        self.links
            .related
            .update_scoped(
                &context.db,
                &context.pivot_scope,
                record_key::<J>(&link).0,
                pivot,
            )
            .await?;
        context.db.commit().await?;
        Ok(())
    }

    pub async fn delete(
        &self,
        viewer: &Viewer,
        owner: EntityKey<O>,
        id: EntityKey<R>,
    ) -> StoreResult<()> {
        let mut context = self.context(viewer, owner, LockType::Share).await?;
        let target = self.target(&context, id.clone()).await?;
        self.bind_target(&mut context, &target);
        let link = self
            .link(&context)
            .await?
            .ok_or_else(|| ResourceError::not_found("Relation not found"))?;
        self.links
            .related
            .delete_scoped(
                &context.db,
                context.pivot_scope.condition,
                record_key::<J>(&link).0,
            )
            .await?;
        self.related
            .delete_scoped(&context.db, context.related_scope.condition, id)
            .await?;
        context.db.commit().await?;
        Ok(())
    }
}
