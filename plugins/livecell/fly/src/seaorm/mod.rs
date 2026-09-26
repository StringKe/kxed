mod audit;
mod columns;
mod crud;
mod cursor;
mod error;
mod foreign_keys;
mod has_many;
mod key;
mod many_to_many;
mod query;
mod scope;
#[cfg(test)]
mod tests;

pub use columns::ColumnRule;
pub use error::{StoreError, StoreResult};
pub use has_many::HasMany;
pub use key::{record_key, RecordKey};
pub use many_to_many::ManyToMany;
pub use scope::DataScope;
pub use sea_orm;

use crate::{ResourceError, ResourceFuture};
use audit::Audit;
use kxed_livecell_sdui::{record_loader, RecordSource, TableQuery, Viewer};
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, PrimaryKeyToColumn, PrimaryKeyTrait};
use serde::Serialize;
use serde_json::Value;
use std::{collections::BTreeMap, future::Future, sync::Arc};

pub type EntityKey<E> = <<E as EntityTrait>::PrimaryKey as PrimaryKeyTrait>::ValueType;
type ScopeResolver<E> = Arc<dyn Fn(Viewer) -> ResourceFuture<'static, DataScope<E>> + Send + Sync>;
type Projection<E> = Arc<dyn Fn(&<E as EntityTrait>::Model) -> Value + Send + Sync>;

#[derive(Clone)]
pub struct SeaOrmStore<E: EntityTrait> {
    db: DatabaseConnection,
    columns: BTreeMap<String, ColumnRule<E::Column>>,
    scope: ScopeResolver<E>,
    project: Projection<E>,
    key_field: String,
    audit: Audit<E>,
}

impl<E: EntityTrait> SeaOrmStore<E> {
    pub fn new<F, Fut, P>(
        db: DatabaseConnection,
        columns: impl IntoIterator<Item = ColumnRule<E::Column>>,
        scope: F,
        project: P,
    ) -> Result<Self, ResourceError>
    where
        F: Fn(Viewer) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<DataScope<E>, ResourceError>> + Send + 'static,
        P: Fn(&E::Model) -> Value + Send + Sync + 'static,
    {
        let mut rules = BTreeMap::new();
        for rule in columns {
            if rule.update && E::PrimaryKey::from_column(rule.column).is_some() {
                return Err(ResourceError::failed(
                    "Primary key columns cannot be updated",
                ));
            }
            if rules
                .insert(rule.column.json_key().to_string(), rule)
                .is_some()
            {
                return Err(ResourceError::failed("Duplicate column rule"));
            }
        }
        Ok(Self {
            db,
            columns: rules,
            scope: Arc::new(move |viewer| Box::pin(scope(viewer))),
            project: Arc::new(project),
            key_field: "id".to_string(),
            audit: Audit::detect(),
        })
    }

    pub fn key_field(mut self, field: impl Into<String>) -> Self {
        self.key_field = field.into();
        self
    }

    pub fn records(&self, viewer: &Viewer) -> Arc<dyn RecordSource>
    where
        E::Model: serde::de::DeserializeOwned
            + Serialize
            + sea_orm::IntoActiveModel<E::ActiveModel>
            + Sync,
        E::ActiveModel: sea_orm::TryIntoModel<E::Model>,
        EntityKey<E>: Serialize,
    {
        let store = self.clone();
        let viewer = viewer.clone();
        record_loader(move |query: TableQuery| {
            let store = store.clone();
            let viewer = viewer.clone();
            async move {
                store
                    .list(&viewer, &query)
                    .await
                    .map_err(|error| ResourceError::from(error).into())
            }
        })
    }
}
