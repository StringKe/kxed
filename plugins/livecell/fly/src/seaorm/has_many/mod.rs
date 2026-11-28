mod association;
mod crud;

use super::{foreign_keys, ColumnRule, DataScope, EntityKey, SeaOrmStore, StoreResult};
use crate::{RecordAudit, ResourceError, ResourceErrorKind};
use kxed_livecell_sdui::Viewer;
use sea_orm::{
    sea_query::LockType, DatabaseTransaction, EntityTrait, ModelTrait, QueryFilter, QuerySelect,
    Value,
};
use std::{future::Future, sync::Arc};

#[derive(Clone)]
pub struct HasMany<O: EntityTrait, R: EntityTrait> {
    pub(super) owner: SeaOrmStore<O>,
    pub(super) related: SeaOrmStore<R>,
    pub(super) keys: foreign_keys::KeyPairs<O, R>,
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
        let keys = foreign_keys::validate::<O, R>(keys)?;
        Ok(HasMany {
            owner: self.clone(),
            related: self.related(columns, scope, project)?,
            keys,
        })
    }
}

impl<O: EntityTrait, R: EntityTrait> HasMany<O, R> {
    pub fn with_key_field(mut self, field: impl Into<String>) -> Self {
        self.related = self.related.with_key_field(field);
        self
    }

    pub fn with_audit(mut self, audit: Arc<dyn RecordAudit>) -> Result<Self, ResourceError> {
        self.related = self.related.with_audit(audit)?;
        Ok(self)
    }

    async fn context(&self, viewer: &Viewer, owner_id: EntityKey<O>) -> StoreResult<Context<R>> {
        let owner_scope = self.owner.resolve(viewer).await?;
        let related_scope = self.related.resolve(viewer).await?;
        let lock = self.owner.row_lock(LockType::Share).await?;
        let db = self.owner.begin().await?;
        // 共享锁阻止父记录归属变化，同时允许不同子记录并行操作。
        let owner = O::find_by_id(owner_id)
            .filter(owner_scope.condition)
            .lock(lock)
            .one(&db)
            .await?
            .ok_or_else(|| {
                ResourceError::builtin(ResourceErrorKind::NotFound, "fly-error-owner-not-found")
            })?;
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
