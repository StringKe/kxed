use crate::hydrate::key_value;
use crate::{IndexSchema, SearchError, Searchable};
use kxed_plugin_seaorm::sea_orm::{
    ColumnTrait, DatabaseConnection, Iterable, PrimaryKeyToColumn, QueryFilter,
};
use serde_json::Value;
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

/// 回读结果：`Missing` 包括行已不存在、主键格式不符与 `document()` 返回 `None`，同步为删除。
pub(crate) enum Loaded {
    Document(Value),
    Missing,
    Broken(String),
}

type LoadFuture = Pin<Box<dyn Future<Output = Result<Vec<(String, Loaded)>, SearchError>> + Send>>;
type Loader = Arc<dyn Fn(Arc<DatabaseConnection>, Vec<String>) -> LoadFuture + Send + Sync>;

pub(crate) struct Entry {
    pub schema: IndexSchema,
    pub load: Loader,
}

/// relay 按 outbox 行里的索引名找到实体类型，回读业务行生成文档。
/// 每个索引名只对应一个实体，重复注册以后注册的为准。
#[derive(Default)]
pub struct SyncRegistry {
    entries: HashMap<&'static str, Entry>,
}

impl SyncRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register<M: Searchable + 'static>(mut self) -> Self {
        let load: Loader = Arc::new(
            |db: Arc<DatabaseConnection>, keys: Vec<String>| -> LoadFuture {
                Box::pin(load::<M>(db, keys))
            },
        );
        self.entries.insert(
            M::INDEX,
            Entry {
                schema: M::schema(),
                load,
            },
        );
        self
    }

    pub fn indexes(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.entries.keys().copied()
    }

    pub fn contains(&self, index: &str) -> bool {
        self.entries.contains_key(index)
    }

    pub(crate) fn get(&self, index: &str) -> Option<&Entry> {
        self.entries.get(index)
    }
}

/// 用 `M::find()` 而不是 `visible()`：软删除行也要读到，交给 `document()` 决定删除。
async fn load<M: Searchable + 'static>(
    db: Arc<DatabaseConnection>,
    keys: Vec<String>,
) -> Result<Vec<(String, Loaded)>, SearchError> {
    let column = single_key::<M>("sync")?;
    let column_type = column.def().get_column_type().clone();
    let mut values = Vec::with_capacity(keys.len());
    for key in &keys {
        if let Some(value) = key_value(&column_type, key)? {
            values.push(value);
        }
    }
    let mut found = HashMap::with_capacity(values.len());
    if !values.is_empty() {
        let rows = M::find()
            .filter(column.is_in(values))
            .all(&*db)
            .await
            .map_err(|error| SearchError::database("search sync load", &error))?;
        for model in rows {
            let loaded = match M::document(&model) {
                None => Loaded::Missing,
                Some(document) => match serde_json::to_value(document) {
                    Ok(document) => Loaded::Document(document),
                    Err(_) => {
                        Loaded::Broken(format!("document for {} is not serializable", M::INDEX))
                    }
                },
            };
            found.insert(M::key(&model), loaded);
        }
    }
    Ok(keys
        .into_iter()
        .map(|key| {
            let loaded = found.remove(&key).unwrap_or(Loaded::Missing);
            (key, loaded)
        })
        .collect())
}

/// 主键迭代器不是 `Send`，在同步函数里取完，不跨 await 持有。
pub(crate) fn single_key<M: Searchable>(operation: &str) -> Result<M::Column, SearchError> {
    let mut primary = M::PrimaryKey::iter();
    match (primary.next(), primary.next()) {
        (Some(column), None) => Ok(column.into_column()),
        _ => Err(SearchError::unsupported(format!(
            "{operation} requires a single-column primary key"
        ))),
    }
}
