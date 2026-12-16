use super::HasMany;
use crate::fly::seaorm::error::commit;
use crate::fly::seaorm::{EntityKey, RecordKey, StoreResult};
use crate::fly::ResourceError;
use crate::sdui::{record_loader, RecordPage, SharedRecordSource, TableQuery, Viewer};
use sea_orm::{EntityTrait, IntoActiveModel, TryIntoModel};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::Value;

impl<O: EntityTrait, R: EntityTrait> HasMany<O, R> {
    pub async fn find(
        &self,
        viewer: &Viewer,
        owner: EntityKey<O>,
        id: EntityKey<R>,
    ) -> StoreResult<Option<R::Model>> {
        let context = self.context(viewer, owner).await?;
        let record = self
            .related
            .find_scoped(&context.db, context.attached_scope().condition, id)
            .await?;
        context.db.commit().await?;
        Ok(record)
    }

    pub async fn delete(
        &self,
        viewer: &Viewer,
        owner: EntityKey<O>,
        id: EntityKey<R>,
    ) -> StoreResult<()> {
        let context = self.context(viewer, owner).await?;
        self.related
            .delete_scoped(&context.db, viewer, context.attached_scope().condition, id)
            .await?;
        commit(context.db).await?;
        Ok(())
    }
}

impl<O: EntityTrait, R: EntityTrait> HasMany<O, R>
where
    R::Model: DeserializeOwned + Serialize + IntoActiveModel<R::ActiveModel>,
    R::ActiveModel: TryIntoModel<R::Model>,
    EntityKey<R>: Clone,
{
    pub async fn create(
        &self,
        viewer: &Viewer,
        owner: EntityKey<O>,
        data: &Value,
    ) -> StoreResult<RecordKey<EntityKey<R>>> {
        let context = self.context(viewer, owner).await?;
        let id = self
            .related
            .insert_scoped(&context.db, viewer, &context.attached_scope(), data)
            .await?;
        commit(context.db).await?;
        Ok(id)
    }

    pub async fn update(
        &self,
        viewer: &Viewer,
        owner: EntityKey<O>,
        id: EntityKey<R>,
        data: &Value,
    ) -> StoreResult<()> {
        let context = self.context(viewer, owner).await?;
        self.related
            .update_scoped(&context.db, viewer, &context.attached_scope(), id, data)
            .await?;
        commit(context.db).await?;
        Ok(())
    }
}

impl<O: EntityTrait, R: EntityTrait> HasMany<O, R>
where
    R::Model: DeserializeOwned + Serialize + IntoActiveModel<R::ActiveModel> + Sync,
    R::ActiveModel: TryIntoModel<R::Model>,
    EntityKey<R>: Serialize,
{
    pub async fn list(
        &self,
        viewer: &Viewer,
        owner: EntityKey<O>,
        query: &TableQuery,
    ) -> StoreResult<RecordPage> {
        let context = self.context(viewer, owner).await?;
        let page = self
            .related
            .list_scoped(
                &context.db,
                viewer,
                context.attached_scope().condition,
                query,
            )
            .await?;
        context.db.commit().await?;
        Ok(page)
    }

    pub fn records(&self, viewer: &Viewer, owner: EntityKey<O>) -> SharedRecordSource
    where
        EntityKey<O>: Clone + Sync,
    {
        let relation = self.clone();
        let viewer = viewer.clone();
        record_loader(move |query: TableQuery| {
            let relation = relation.clone();
            let viewer = viewer.clone();
            let owner = owner.clone();
            async move {
                relation
                    .list(&viewer, owner, &query)
                    .await
                    .map_err(|error| ResourceError::from(error).into())
            }
        })
    }
}
