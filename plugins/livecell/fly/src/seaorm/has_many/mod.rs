mod association;
mod crud;

use super::{ColumnRule, DataScope, EntityKey, SeaOrmStore, StoreResult};
use crate::ResourceError;
use kxed_livecell_sdui::Viewer;
use sea_orm::{
    ColumnTrait, DatabaseTransaction, EntityTrait, Iterable, ModelTrait, PrimaryKeyToColumn,
    QueryFilter, QuerySelect, TransactionTrait, Value,
};
use std::{collections::BTreeSet, future::Future};

#[derive(Clone)]
pub struct HasMany<O: EntityTrait, R: EntityTrait> {
    owner: SeaOrmStore<O>,
    related: SeaOrmStore<R>,
    keys: Vec<(O::Column, R::Column)>,
}

impl<O: EntityTrait> SeaOrmStore<O> {
    pub fn has_many<R, F, Fut, P>(
        &self,
        keys: impl IntoIterator<Item = (O::Column, R::Column)>,
        columns: impl IntoIterator<Item = ColumnRule<R::Column>>,
        scope: F,
        project: P,
    ) -> Result<HasMany<O, R>, ResourceError>
    where
        R: EntityTrait,
        F: Fn(Viewer) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<DataScope<R>, ResourceError>> + Send + 'static,
        P: Fn(&R::Model) -> serde_json::Value + Send + Sync + 'static,
    {
        let keys: Vec<_> = keys.into_iter().collect();
        let owner_keys: BTreeSet<_> = O::PrimaryKey::iter()
            .map(|key| key.into_column().json_key().to_string())
            .collect();
        let mapped: BTreeSet<_> = keys
            .iter()
            .map(|(owner, _)| owner.json_key().to_string())
            .collect();
        let foreign: BTreeSet<_> = keys
            .iter()
            .map(|(_, related)| related.json_key().to_string())
            .collect();
        if keys.is_empty()
            || owner_keys != mapped
            || mapped.len() != keys.len()
            || foreign.len() != keys.len()
        {
            return Err(ResourceError::failed(
                "A relation must map every owner primary key to a distinct foreign column",
            ));
        }
        if keys.iter().any(|(owner, related)| {
            owner.def().get_column_type() != related.def().get_column_type()
        }) {
            return Err(ResourceError::failed(
                "Relation foreign columns must use the owner key column types",
            ));
        }
        Ok(HasMany {
            owner: self.clone(),
            related: SeaOrmStore::new(self.db.clone(), columns, scope, project)?,
            keys,
        })
    }
}

impl<O: EntityTrait, R: EntityTrait> HasMany<O, R> {
    pub fn key_field(mut self, field: impl Into<String>) -> Self {
        self.related = self.related.key_field(field);
        self
    }

    async fn context(&self, viewer: &Viewer, owner_id: EntityKey<O>) -> StoreResult<Context<R>> {
        let owner_scope = (self.owner.scope)(viewer.clone()).await?;
        let related_scope = (self.related.scope)(viewer.clone()).await?;
        let db = self.owner.db.begin().await?;
        // 共享锁阻止父记录归属变化，同时允许不同子记录并行操作。
        let owner = O::find_by_id(owner_id)
            .filter(owner_scope.condition)
            .lock_shared()
            .one(&db)
            .await?
            .ok_or_else(|| ResourceError::not_found("Owner record not found"))?;
        let keys = self
            .keys
            .iter()
            .map(|(source, target)| (*target, owner.get(*source)))
            .collect();
        Ok(Context {
            db,
            scope: related_scope,
            keys,
        })
    }
}

struct Context<R: EntityTrait> {
    db: DatabaseTransaction,
    scope: DataScope<R>,
    keys: Vec<(R::Column, Value)>,
}

impl<R: EntityTrait> Context<R> {
    fn attached_scope(&self) -> DataScope<R> {
        self.keys
            .iter()
            .fold(self.scope.clone(), |scope, (column, value)| {
                scope.bind(*column, value.clone())
            })
    }
}
