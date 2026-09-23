use super::{DataScope, EntityKey, RecordKey, SeaOrmStore, StoreResult};
use crate::ResourceError;
use kxed_livecell_sdui::Viewer;
use sea_orm::{
    sea_query::IntoValueTuple, ActiveModelTrait, ColumnTrait, Condition, ConnectionTrait,
    EntityTrait, IntoActiveModel, Iterable, PrimaryKeyToColumn, QueryFilter, TransactionTrait,
    TryIntoModel,
};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::{Map, Value};

impl<E: EntityTrait> SeaOrmStore<E> {
    pub async fn find(&self, viewer: &Viewer, id: EntityKey<E>) -> StoreResult<E::Model> {
        let scope = (self.scope)(viewer.clone()).await?;
        self.find_scoped(&self.db, scope.condition, id).await
    }

    pub(super) async fn find_scoped<C: ConnectionTrait>(
        &self,
        db: &C,
        condition: Condition,
        id: EntityKey<E>,
    ) -> StoreResult<E::Model> {
        Ok(E::find_by_id(id)
            .filter(condition)
            .one(db)
            .await?
            .ok_or_else(|| ResourceError::not_found("Record not found"))?)
    }

    pub async fn delete(&self, viewer: &Viewer, id: EntityKey<E>) -> StoreResult<()> {
        let scope = (self.scope)(viewer.clone()).await?;
        self.delete_scoped(&self.db, scope.condition, id).await
    }

    pub(super) async fn delete_scoped<C: ConnectionTrait>(
        &self,
        db: &C,
        condition: Condition,
        id: EntityKey<E>,
    ) -> StoreResult<()> {
        let result = E::delete_many()
            .filter(condition)
            .filter(key_condition::<E>(id))
            .exec(db)
            .await?;
        if result.rows_affected == 0 {
            return Err(ResourceError::not_found("Record not found").into());
        }
        Ok(())
    }
}

impl<E: EntityTrait> SeaOrmStore<E>
where
    E::Model: DeserializeOwned + Serialize + IntoActiveModel<E::ActiveModel>,
    E::ActiveModel: TryIntoModel<E::Model>,
    EntityKey<E>: Clone,
{
    pub async fn create(
        &self,
        viewer: &Viewer,
        data: &Value,
    ) -> StoreResult<RecordKey<EntityKey<E>>> {
        let scope = (self.scope)(viewer.clone()).await?;
        let transaction = self.db.begin().await?;
        let id = self.insert_scoped(&transaction, &scope, data).await?;
        transaction.commit().await?;
        Ok(id)
    }

    pub(super) async fn insert_scoped<C: ConnectionTrait>(
        &self,
        db: &C,
        scope: &DataScope<E>,
        data: &Value,
    ) -> StoreResult<RecordKey<EntityKey<E>>> {
        let mut model = self.input(data, scope, true)?;
        for (column, value) in &scope.fixed {
            model.set(*column, value.clone());
        }
        let result = E::insert(model).exec(db).await?;
        let found = E::find_by_id(result.last_insert_id.clone())
            .filter(scope.condition.clone())
            .one(db)
            .await?;
        if found.is_none() {
            return Err(
                ResourceError::denied("The new record is outside the allowed scope").into(),
            );
        }
        Ok(RecordKey(result.last_insert_id))
    }

    pub async fn update(&self, viewer: &Viewer, id: EntityKey<E>, data: &Value) -> StoreResult<()> {
        let scope = (self.scope)(viewer.clone()).await?;
        self.update_scoped(&self.db, &scope, id, data).await
    }

    pub(super) async fn update_scoped<C: ConnectionTrait>(
        &self,
        db: &C,
        scope: &DataScope<E>,
        id: EntityKey<E>,
        data: &Value,
    ) -> StoreResult<()> {
        let model = self.input(data, scope, false)?;
        let condition = scope.condition.clone().add(key_condition::<E>(id));
        let result = E::update_many()
            .set(model)
            .filter(condition.clone())
            .exec(db)
            .await?;
        if result.rows_affected == 0 && E::find().filter(condition).one(db).await?.is_none() {
            return Err(ResourceError::not_found("Record not found").into());
        }
        Ok(())
    }

    pub(super) fn input(
        &self,
        data: &Value,
        scope: &DataScope<E>,
        creating: bool,
    ) -> StoreResult<E::ActiveModel> {
        let data = data
            .as_object()
            .ok_or_else(|| ResourceError::failed("Expected a record object"))?;
        let mut writable = Map::new();
        for (name, rule) in &self.columns {
            let allowed = if creating { rule.create } else { rule.update };
            let fixed = scope
                .fixed
                .iter()
                .any(|(column, _)| column.json_key() == name);
            if allowed && !fixed {
                if let Some(value) = data.get(name) {
                    writable.insert(name.clone(), value.clone());
                }
            }
        }
        Ok(E::ActiveModel::from_json(Value::Object(writable))?)
    }
}

pub(super) fn key_condition<E: EntityTrait>(id: EntityKey<E>) -> Condition {
    let mut condition = Condition::all();
    for (column, value) in E::PrimaryKey::iter()
        .map(PrimaryKeyToColumn::into_column)
        .zip(id.into_value_tuple())
    {
        condition = condition.add(column.eq(value));
    }
    condition
}
