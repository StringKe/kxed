use super::{Context, HasMany};
use crate::fly::seaorm::{crud::key_condition, error::commit, EntityKey, StoreResult};
use crate::fly::ResourceError;
use crate::fly::ResourceErrorKind::{Conflict, Denied, NotFound};
use crate::sdui::Viewer;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, Condition, EntityTrait, ModelTrait, PrimaryKeyToColumn,
    QueryFilter, QuerySelect, Value,
};

impl<O: EntityTrait, R: EntityTrait> HasMany<O, R>
where
    EntityKey<R>: Clone,
{
    pub async fn associate(
        &self,
        viewer: &Viewer,
        owner: EntityKey<O>,
        id: EntityKey<R>,
    ) -> StoreResult<()> {
        let context = self.context(viewer, owner).await?;
        let columns = context.mutable_keys(false)?;
        let record = R::find_by_id(id.clone())
            .filter(context.scope.condition.clone())
            .lock_exclusive()
            .one(&context.db)
            .await?
            .ok_or_else(|| ResourceError::builtin(NotFound, "fly-error-related-not-found"))?;
        if columns
            .iter()
            .all(|(column, value)| record.get(*column) == *value)
        {
            context.db.commit().await?;
            return Ok(());
        }
        if columns
            .iter()
            .any(|(column, value)| record.get(*column) != value.as_null())
        {
            return Err(ResourceError::builtin(Conflict, "fly-error-owned-elsewhere").into());
        }
        let mut available = context.scope.condition.clone();
        for (column, _) in &columns {
            available = available.add(column.is_null());
        }
        self.write(&context, viewer, id.clone(), available, columns)
            .await?;
        self.related
            .require_scoped(&context.db, context.attached_scope().condition, id)
            .await?;
        commit(context.db).await?;
        Ok(())
    }

    pub async fn dissociate(
        &self,
        viewer: &Viewer,
        owner: EntityKey<O>,
        id: EntityKey<R>,
    ) -> StoreResult<()> {
        let context = self.context(viewer, owner).await?;
        let columns = context
            .mutable_keys(true)?
            .into_iter()
            .map(|(column, value)| (column, value.as_null()))
            .collect();
        self.write(
            &context,
            viewer,
            id.clone(),
            context.attached_scope().condition,
            columns,
        )
        .await?;
        self.related
            .require_scoped(&context.db, context.scope.condition.clone(), id)
            .await?;
        commit(context.db).await?;
        Ok(())
    }

    async fn write(
        &self,
        context: &Context<R>,
        viewer: &Viewer,
        id: EntityKey<R>,
        condition: Condition,
        columns: Vec<(R::Column, Value)>,
    ) -> StoreResult<()> {
        let mut model = <R::ActiveModel as ActiveModelTrait>::default();
        for (column, value) in columns {
            model.set(column, value);
        }
        self.related.stamp_updated(viewer, &mut model)?;
        let result = R::update_many()
            .set(model)
            .filter(condition)
            .filter(key_condition::<R>(id))
            .exec(&context.db)
            .await?;
        if result.rows_affected == 0 {
            return Err(ResourceError::builtin(NotFound, "fly-error-related-not-found").into());
        }
        Ok(())
    }
}

impl<R: EntityTrait> Context<R> {
    fn mutable_keys(&self, nullable: bool) -> StoreResult<Vec<(R::Column, Value)>> {
        let mut columns = Vec::new();
        for (column, value) in &self.keys {
            let fixed = self
                .scope
                .fixed
                .iter()
                .find(|(fixed, _)| fixed.json_key() == column.json_key());
            if let Some((_, fixed)) = fixed {
                if fixed != value {
                    return Err(ResourceError::builtin(Denied, "fly-error-relation-scope").into());
                }
                continue;
            }
            if R::PrimaryKey::from_column(*column).is_some() {
                return Err(
                    ResourceError::builtin(Denied, "fly-error-relation-primary-key").into(),
                );
            }
            if nullable && !column.def().is_null() {
                return Err(
                    ResourceError::builtin(Denied, "fly-error-relation-not-nullable").into(),
                );
            }
            columns.push((*column, value.clone()));
        }
        if columns.is_empty() {
            return Err(ResourceError::builtin(Denied, "fly-error-relation-owner-fixed").into());
        }
        Ok(columns)
    }
}
