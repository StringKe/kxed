use crate::hydrate::key_value;
use crate::{IndexSchema, SearchError, Searchable};
use kxed_plugin_seaorm::sea_orm::sea_query::ColumnType;
use kxed_plugin_seaorm::sea_orm::{
    ColumnTrait, DatabaseConnection, DbErr, Iterable, PrimaryKeyToColumn, QueryFilter,
    Value as DbValue,
};
use kxed_plugin_seaorm::ErrorCause;
use serde_json::Value;
use std::collections::HashMap;
use std::future::Future;
use std::panic::AssertUnwindSafe;
use std::pin::Pin;
use std::sync::Arc;

/// 回读结果：`Missing` 包括行已不存在、主键格式不符与 `document()` 返回 `None`，同步为删除；
/// `Broken` 直接进 dead letter，`Failed` 是单行回读语句错误，按可重试消耗 attempts。
pub(crate) enum Loaded {
    Document(Value),
    Missing,
    Broken(String),
    Failed(String),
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

    pub(crate) fn schemas(&self) -> impl Iterator<Item = &IndexSchema> + '_ {
        self.entries.values().map(|entry| &entry.schema)
    }

    pub fn contains(&self, index: &str) -> bool {
        self.entries.contains_key(index)
    }

    pub(crate) fn get(&self, index: &str) -> Option<&Entry> {
        self.entries.get(index)
    }
}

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
    let mut found = match fetch::<M>(&db, column, values, None).await {
        Ok(Some(found)) => found,
        Err(failure) if keys.len() < 2 || failure.error == SearchError::Unavailable => {
            return Err(failure.error)
        }
        // 整批语句失败或某行的 `key()` panic 时逐行重读，只让坏行计入失败。
        Ok(None) => isolate::<M>(&db, column, &column_type, &keys, None).await?,
        Err(failure) => {
            let code = failure.code.as_deref();
            isolate::<M>(&db, column, &column_type, &keys, code).await?
        }
    };
    Ok(keys
        .into_iter()
        .map(|key| {
            let loaded = found.remove(&key).unwrap_or(Loaded::Missing);
            (key, loaded)
        })
        .collect())
}

/// 回读语句的失败；`code` 只在数据库服务端返回了错误码时有值，解码失败等客户端错误为 `None`。
struct Failure {
    error: SearchError,
    code: Option<String>,
}

impl Failure {
    fn of(error: &DbErr) -> Self {
        let cause = ErrorCause::of(error);
        Self {
            error: SearchError::database("search sync load", error),
            code: (cause.kind == "database").then_some(cause.code).flatten(),
        }
    }
}

/// 用 `M::find()` 而不是 `visible()`：软删除行也要读到，交给 `document()` 决定删除。
/// 返回 `None` 表示某行的 `key()` panic，无法对应到输入 key；`input` 是逐行重读时的那个 key。
async fn fetch<M: Searchable>(
    db: &DatabaseConnection,
    column: M::Column,
    values: Vec<DbValue>,
    input: Option<&str>,
) -> Result<Option<HashMap<String, Loaded>>, Failure> {
    let mut found = HashMap::with_capacity(values.len());
    if values.is_empty() {
        return Ok(Some(found));
    }
    let rows = M::find()
        .filter(column.is_in(values))
        .all(db)
        .await
        .map_err(|error| Failure::of(&error))?;
    for model in rows {
        let Ok(key) = guard::<M, _>("key", input.unwrap_or_default(), || M::key(&model)) else {
            return Ok(None);
        };
        let document = guard::<M, _>("document", &key, || {
            M::document(&model).map(serde_json::to_value)
        });
        let loaded = match document {
            Err(reason) => Loaded::Broken(reason),
            Ok(None) => Loaded::Missing,
            Ok(Some(Ok(document))) => Loaded::Document(document),
            Ok(Some(Err(_))) => {
                Loaded::Broken(format!("document for {} is not serializable", M::INDEX))
            }
        };
        found.insert(key, loaded);
    }
    Ok(Some(found))
}

/// 连接层与暂时性错误仍按整批不可达返回，其余单行错误只记在该 key 上。第一条单行重读回与整批相同的
/// 服务端错误码时，错误与行无关（例如资源耗尽），整批按不可达返回，不再逐行放大。
async fn isolate<M: Searchable>(
    db: &DatabaseConnection,
    column: M::Column,
    column_type: &ColumnType,
    keys: &[String],
    batch_code: Option<&str>,
) -> Result<HashMap<String, Loaded>, SearchError> {
    let mut found = HashMap::with_capacity(keys.len());
    let mut first = true;
    for key in keys {
        let Some(value) = key_value(column_type, key)? else {
            continue;
        };
        let fetched = fetch::<M>(db, column, vec![value], Some(key.as_str())).await;
        let shared = std::mem::take(&mut first)
            && batch_code.is_some()
            && matches!(&fetched, Err(failure) if failure.code.as_deref() == batch_code);
        match fetched {
            Ok(Some(rows)) => found.extend(rows),
            Ok(None) => {
                let reason = format!("key for {} panicked", M::INDEX);
                found.insert(key.clone(), Loaded::Broken(reason));
            }
            Err(failure) if shared || failure.error == SearchError::Unavailable => {
                return Err(SearchError::Unavailable)
            }
            Err(failure) => {
                found.insert(key.clone(), Loaded::Failed(failure.error.to_string()));
            }
        }
    }
    Ok(found)
}

/// 应用实现的 panic 不越过 relay：托管任务 panic 会让进程终局退出，被领取的行永远进不了 dead letter。
fn guard<M: Searchable, T>(call: &str, key: &str, run: impl FnOnce() -> T) -> Result<T, String> {
    std::panic::catch_unwind(AssertUnwindSafe(run)).map_err(|payload| {
        let message = payload
            .downcast_ref::<&str>()
            .copied()
            .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
            .unwrap_or("non-string panic payload");
        tracing::error!(
            index = M::INDEX,
            key,
            call,
            panic = message,
            "search sync callback panicked"
        );
        format!("{call} for {} panicked", M::INDEX)
    })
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
