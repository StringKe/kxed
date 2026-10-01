use super::{Context, HasMany};
use crate::seaorm::{crud::key_condition, error::commit_failure, EntityKey, StoreResult};
use crate::ResourceError;
use kxed_livecell_sdui::Viewer;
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
            .ok_or_else(|| ResourceError::not_found("Related record not found"))?;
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
            return Err(ResourceError::conflict("Record already belongs to another owner").into());
        }
        let mut available = context.scope.condition.clone();
        for (column, _) in &columns {
            available = available.add(column.is_null());
        }
        self.write(&context, viewer, id.clone(), available, columns)
            .await?;
        self.related
            .find_scoped(&context.db, context.attached_scope().condition, id)
            .await?;
        context.db.commit().await.map_err(commit_failure)?;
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
            .find_scoped(&context.db, context.scope.condition.clone(), id)
            .await?;
        context.db.commit().await.map_err(commit_failure)?;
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
            return Err(ResourceError::not_found("Related record not found").into());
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
                    return Err(
                        ResourceError::denied("Relation conflicts with record scope").into(),
                    );
                }
                continue;
            }
            if R::PrimaryKey::from_column(*column).is_some() {
                return Err(ResourceError::denied("Relation cannot change a primary key").into());
            }
            if nullable && !column.def().is_null() {
                return Err(ResourceError::denied("Relation foreign key is not nullable").into());
            }
            columns.push((*column, value.clone()));
        }
        if columns.is_empty() {
            return Err(
                ResourceError::denied("Relation ownership is fixed by record scope").into(),
            );
        }
        Ok(columns)
    }
}
