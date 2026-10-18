mod cursor;
mod mutation;
mod query;
mod selection;

use super::{
    foreign_keys, record_key, ColumnRule, DataScope, EntityKey, HasMany, SeaOrmStore, StoreError,
    StoreResult,
};
use crate::ResourceErrorKind::{Conflict, NotFound};
use crate::{RecordAudit, ResourceError};
use kxed_livecell_sdui::Viewer;
use sea_orm::{
    sea_query::LockType, ColumnTrait, Condition, DatabaseTransaction, EntityTrait, ModelTrait,
    QueryFilter, QuerySelect,
};
use std::{future::Future, sync::Arc};

#[derive(Clone)]
pub struct ManyToMany<O: EntityTrait, R: EntityTrait, J: EntityTrait> {
    links: HasMany<O, J>,
    related: SeaOrmStore<R>,
    keys: foreign_keys::KeyPairs<R, J>,
    pivot_field: String,
}

impl<O: EntityTrait, J: EntityTrait> HasMany<O, J> {
    pub fn many_to_many<R, F, Fut, P>(
        self,
        keys: impl IntoIterator<Item = (R::Column, J::Column)>,
        columns: impl IntoIterator<Item = ColumnRule<R::Column>>,
        scope: F,
        project: P,
    ) -> Result<ManyToMany<O, R, J>, ResourceError>
    where
        R: EntityTrait,
        F: Fn(Viewer) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<DataScope<R>, ResourceError>> + Send + 'static,
        P: Fn(&R::Model) -> serde_json::Value + Send + Sync + 'static,
    {
        let keys = foreign_keys::validate::<R, J>(keys)?;
        if R::default().table_ref() == J::default().table_ref() {
            return Err(ResourceError::failed(
                "A many-to-many relation needs a separate pivot table",
            ));
        }
        let related = self.owner.related(columns, scope, project)?;
        Ok(ManyToMany {
            links: self,
            related,
            keys,
            pivot_field: "pivot".to_string(),
        })
    }
}

impl<O: EntityTrait, R: EntityTrait, J: EntityTrait> ManyToMany<O, R, J> {
    fn pivot_column<'a>(&self, field: &'a str) -> Option<&'a str> {
        field.strip_prefix(&self.pivot_field)?.strip_prefix('.')
    }

    pub fn with_key_field(mut self, field: impl Into<String>) -> Self {
        self.related = self.related.with_key_field(field);
        self
    }

    pub fn with_pivot_field(mut self, field: impl Into<String>) -> Self {
        self.pivot_field = field.into();
        self
    }

    pub fn with_audit(mut self, audit: Arc<dyn RecordAudit>) -> Result<Self, ResourceError> {
        self.related = self.related.with_audit(audit)?;
        Ok(self)
    }

    async fn context(
        &self,
        viewer: &Viewer,
        owner: EntityKey<O>,
        lock: LockType,
    ) -> StoreResult<Context<R, J>> {
        let owner_scope = self.links.owner.resolve(viewer).await?;
        let related_scope = self.related.resolve(viewer).await?;
        let mut pivot_scope = self.links.related.resolve(viewer).await?;
        let lock = self.links.owner.row_lock(lock).await?;
        let db = self.links.owner.begin().await?;
        let owner = O::find_by_id(owner)
            .filter(owner_scope.condition)
            .lock(lock)
            .one(&db)
            .await?
            .ok_or_else(|| ResourceError::builtin(NotFound, "fly-error-owner-not-found"))?;
        let mut pair = Condition::all();
        for (source, target) in &self.links.keys {
            let value = owner.get(*source);
            pair = pair.add(target.eq(value.clone()));
            pivot_scope = pivot_scope.bind(*target, value);
        }
        Ok(Context {
            db,
            related_scope,
            pivot_scope,
            pair,
        })
    }

    /// 随后要写的行必须直接取排他锁：两个事务都先持有共享锁再申请写锁会互相等待，
    /// 数据库判死锁并中止其中一方，而不是让写入排队。
    async fn target(
        &self,
        context: &Context<R, J>,
        id: EntityKey<R>,
        lock: LockType,
    ) -> StoreResult<R::Model> {
        Ok(self
            .find_target(context, id, lock)
            .await?
            .ok_or_else(|| ResourceError::builtin(NotFound, "fly-error-related-not-found"))?)
    }

    async fn find_target(
        &self,
        context: &Context<R, J>,
        id: EntityKey<R>,
        lock: LockType,
    ) -> StoreResult<Option<R::Model>> {
        let lock = self.links.owner.row_lock(lock).await?;
        Ok(R::find_by_id(id)
            .filter(context.related_scope.condition.clone())
            .lock(lock)
            .one(&context.db)
            .await?)
    }

    fn bind_target(&self, context: &mut Context<R, J>, target: &R::Model) {
        for (source, column) in &self.keys {
            let value = target.get(*source);
            context.pair = context.pair.clone().add(column.eq(value.clone()));
            context.pivot_scope = context.pivot_scope.clone().bind(*column, value);
        }
    }

    async fn link(&self, context: &Context<R, J>, lock: LockType) -> StoreResult<Option<J::Model>> {
        let lock = self.links.owner.row_lock(lock).await?;
        let mut found = J::find()
            .filter(context.pivot_scope.condition.clone())
            .lock(lock)
            .limit(2)
            .all(&context.db)
            .await?;
        if found.len() > 1 {
            return Err(ResourceError::builtin(Conflict, "fly-error-pivot-ambiguous").into());
        }
        if found.is_empty() {
            let mut pair = context.pair.clone();
            if let Some(visible) = self.links.related.visibility()? {
                pair = pair.add(visible);
            }
            if J::find().filter(pair).one(&context.db).await?.is_some() {
                return Err(
                    ResourceError::builtin(NotFound, "fly-error-relation-not-found").into(),
                );
            }
        }
        Ok(found.pop())
    }

    pub async fn find(
        &self,
        viewer: &Viewer,
        owner: EntityKey<O>,
        id: EntityKey<R>,
    ) -> StoreResult<Option<(R::Model, J::Model)>> {
        let mut context = self.context(viewer, owner, LockType::Share).await?;
        let Some(target) = self.find_target(&context, id, LockType::Share).await? else {
            context.db.commit().await?;
            return Ok(None);
        };
        self.bind_target(&mut context, &target);
        let link = match self.link(&context, LockType::Share).await {
            Err(StoreError::Resource(error)) if error.kind() == NotFound => None,
            link => link?,
        };
        context.db.commit().await?;
        Ok(link.map(|link| (target, link)))
    }

    pub async fn detach(
        &self,
        viewer: &Viewer,
        owner: EntityKey<O>,
        id: EntityKey<R>,
    ) -> StoreResult<()> {
        let mut context = self.context(viewer, owner, LockType::Share).await?;
        let target = self.target(&context, id, LockType::Share).await?;
        self.bind_target(&mut context, &target);
        let link = self
            .link(&context, LockType::Update)
            .await?
            .ok_or_else(|| ResourceError::builtin(NotFound, "fly-error-relation-not-found"))?;
        self.links
            .related
            .delete_scoped(
                &context.db,
                viewer,
                context.pivot_scope.condition,
                record_key::<J>(&link).0,
            )
            .await?;
        super::error::commit(context.db).await?;
        Ok(())
    }
}

struct Context<R: EntityTrait, J: EntityTrait> {
    db: DatabaseTransaction,
    related_scope: DataScope<R>,
    pivot_scope: DataScope<J>,
    pair: Condition,
}
