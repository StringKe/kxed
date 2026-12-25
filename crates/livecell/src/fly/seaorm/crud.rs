use super::error::commit;
use super::{DataScope, EntityKey, RecordKey, SeaOrmStore, StoreResult};
use crate::fly::ResourceError;
use crate::fly::ResourceErrorKind::{Denied, Invalid, NotFound};
use crate::sdui::Viewer;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, Condition, ConnectionTrait, EntityTrait, IntoActiveModel,
    Iterable, PrimaryKeyToColumn, QueryFilter, TryIntoModel, Value as SeaValue,
    sea_query::IntoValueTuple,
};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Map, Value};

impl<E: EntityTrait> SeaOrmStore<E> {
    pub async fn find(&self, viewer: &Viewer, id: EntityKey<E>) -> StoreResult<Option<E::Model>> {
        let scope = self.resolve(viewer).await?;
        self.find_scoped(&self.db, scope.condition, id).await
    }

    pub(super) async fn find_scoped<C: ConnectionTrait>(
        &self,
        db: &C,
        condition: Condition,
        id: EntityKey<E>,
    ) -> StoreResult<Option<E::Model>> {
        Ok(E::find_by_id(id).filter(condition).one(db).await?)
    }

    pub(super) async fn require_scoped<C: ConnectionTrait>(
        &self,
        db: &C,
        condition: Condition,
        id: EntityKey<E>,
    ) -> StoreResult<E::Model> {
        Ok(self
            .find_scoped(db, condition, id)
            .await?
            .ok_or_else(|| ResourceError::builtin(NotFound, "fly-record-not-found"))?)
    }

    pub async fn delete(&self, viewer: &Viewer, id: EntityKey<E>) -> StoreResult<()> {
        let scope = self.resolve(viewer).await?;
        self.delete_scoped(&self.db, viewer, scope.condition, id)
            .await
    }

    pub(super) async fn delete_scoped<C: ConnectionTrait>(
        &self,
        db: &C,
        viewer: &Viewer,
        condition: Condition,
        id: EntityKey<E>,
    ) -> StoreResult<()> {
        let deletion = self.deletion(viewer)?;
        self.remove(db, condition, id, deletion).await
    }

    /// 无论是否启用审计都物理删除：只给「所指记录随之被物理删除」的中间行使用。
    pub(super) async fn purge_scoped<C: ConnectionTrait>(
        &self,
        db: &C,
        condition: Condition,
        id: EntityKey<E>,
    ) -> StoreResult<()> {
        self.remove(db, condition, id, None).await
    }

    async fn remove<C: ConnectionTrait>(
        &self,
        db: &C,
        condition: Condition,
        id: EntityKey<E>,
        deletion: Option<E::ActiveModel>,
    ) -> StoreResult<()> {
        let key = key_condition::<E>(id);
        let affected = match deletion {
            Some(model) => {
                E::update_many()
                    .set(model)
                    .filter(condition)
                    .filter(key)
                    .exec(db)
                    .await?
                    .rows_affected
            }
            None => {
                E::delete_many()
                    .filter(condition)
                    .filter(key)
                    .exec(db)
                    .await?
                    .rows_affected
            }
        };
        if affected == 0 {
            return Err(ResourceError::builtin(NotFound, "fly-record-not-found").into());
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
        let scope = self.resolve(viewer).await?;
        let transaction = self.begin().await?;
        let id = self
            .insert_scoped(&transaction, viewer, &scope, data)
            .await?;
        commit(transaction).await?;
        Ok(id)
    }

    pub(super) async fn insert_scoped<C: ConnectionTrait>(
        &self,
        db: &C,
        viewer: &Viewer,
        scope: &DataScope<E>,
        data: &Value,
    ) -> StoreResult<RecordKey<EntityKey<E>>> {
        let mut model = self.input(data, scope, true)?;
        for (column, value) in &scope.fixed {
            model.set(*column, value.clone());
        }
        self.stamp_created(viewer, &mut model)?;
        let result = E::insert(model).exec(db).await?;
        let found = E::find_by_id(result.last_insert_id.clone())
            .filter(scope.condition.clone())
            .one(db)
            .await?;
        if found.is_none() {
            return Err(ResourceError::builtin(Denied, "fly-error-created-out-of-scope").into());
        }
        Ok(RecordKey(result.last_insert_id))
    }

    pub async fn update(&self, viewer: &Viewer, id: EntityKey<E>, data: &Value) -> StoreResult<()> {
        let scope = self.resolve(viewer).await?;
        let transaction = self.begin().await?;
        self.update_scoped(&transaction, viewer, &scope, id, data)
            .await?;
        commit(transaction).await?;
        Ok(())
    }

    pub(super) async fn update_scoped<C: ConnectionTrait>(
        &self,
        db: &C,
        viewer: &Viewer,
        scope: &DataScope<E>,
        id: EntityKey<E>,
        data: &Value,
    ) -> StoreResult<()> {
        let mut model = self.input(data, scope, false)?;
        self.stamp_updated(viewer, &mut model)?;
        let condition = scope.condition.clone().add(key_condition::<E>(id));
        let mut write = condition.clone();
        if let Some(column) = self.version {
            let seen = seen_version(data, column)?;
            model.set(column, SeaValue::BigInt(Some(seen + 1)));
            write = write.add(column.eq(seen));
        }
        let result = E::update_many().set(model).filter(write).exec(db).await?;
        if self.version.is_some() && result.rows_affected == 0 {
            // 记录仍在范围内说明版本已被别人推进，否则记录已被删除或不属于当前 viewer。
            return Err(match E::find().filter(condition).one(db).await?.is_some() {
                true => ResourceError::version_conflict(),
                false => ResourceError::builtin(NotFound, "fly-record-not-found"),
            }
            .into());
        }
        // WHERE 只按旧值匹配 scope；写后回读，确认新值没有把记录移出当前 viewer 的范围。
        if E::find().filter(condition).one(db).await?.is_some() {
            return Ok(());
        }
        if result.rows_affected == 0 {
            return Err(ResourceError::builtin(NotFound, "fly-record-not-found").into());
        }
        Err(ResourceError::builtin(Denied, "fly-error-updated-out-of-scope").into())
    }

    pub(super) fn input(
        &self,
        data: &Value,
        scope: &DataScope<E>,
        creating: bool,
    ) -> StoreResult<E::ActiveModel> {
        let data = data
            .as_object()
            .ok_or_else(|| ResourceError::builtin(Invalid, "fly-error-record-object"))?;
        let mut writable = Map::new();
        for (name, rule) in &self.columns {
            let allowed = if creating { rule.create } else { rule.update };
            let fixed = scope
                .fixed
                .iter()
                .any(|(column, _)| column.json_key() == name);
            if allowed
                && !fixed
                && let Some(value) = data.get(name)
            {
                writable.insert(name.clone(), value.clone());
            }
        }
        self.active_model(writable)
    }
}

/// 页面读出记录时的版本，由编辑页写进 `data`；缺失或不是 `i64` 是接线错误，按非法输入拒绝，不写入。
fn seen_version<C: ColumnTrait>(data: &Value, column: C) -> StoreResult<i64> {
    let seen = data.get(column.json_key()).and_then(Value::as_i64);
    seen.filter(|seen| *seen < i64::MAX)
        .ok_or_else(|| ResourceError::operation(Invalid).into())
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
