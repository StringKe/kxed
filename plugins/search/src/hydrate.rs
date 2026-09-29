use crate::condition::column;
use crate::{Scope, SearchError, Searchable};
use kxed_plugin_seaorm::sea_orm::prelude::Uuid;
use kxed_plugin_seaorm::sea_orm::sea_query::{ColumnType, ExprTrait};
use kxed_plugin_seaorm::sea_orm::{
    ColumnTrait, ConnectionTrait, EntityTrait, IdenStatic, Iterable, PrimaryKeyToColumn,
    QueryFilter, Value,
};
use std::collections::HashMap;

/// 回表结果。`stale` 是引擎返回了、但数据库里已不存在或不可见的 key 数量，
/// 同时累加到 `kxed_search_stale_keys_total{index}`，持续增长说明索引同步落后或丢失删除。
pub struct Hydrated<E: EntityTrait> {
    pub models: Vec<E::Model>,
    pub stale: u64,
}

/// 按引擎给出的 key 顺序回表：`pk IN (...)` 叠加 `E::visible()` 与 scope 条件，再按原顺序重排。
pub async fn hydrate<E: Searchable>(
    db: &impl ConnectionTrait,
    keys: &[String],
    scope: &Scope,
) -> Result<Hydrated<E>, SearchError> {
    if keys.is_empty() {
        return Ok(Hydrated {
            models: Vec::new(),
            stale: 0,
        });
    }
    let mut primary = E::PrimaryKey::iter();
    let (Some(key_column), None) = (primary.next(), primary.next()) else {
        return Err(SearchError::unsupported(
            "hydrate requires a single-column primary key",
        ));
    };
    let key_column = key_column.into_column();
    let column_type = key_column.def().get_column_type().clone();
    let mut values = Vec::with_capacity(keys.len());
    for key in keys {
        if let Some(value) = key_value(&column_type, key)? {
            values.push(value);
        }
    }
    let mut found = HashMap::with_capacity(values.len());
    if !values.is_empty() {
        let table = E::default().table_name();
        let rows = E::visible()
            .filter(E::scope(scope))
            .filter(column(table, key_column.as_str()).is_in(values))
            .all(db)
            .await
            .map_err(|error| SearchError::database("search hydrate", &error))?;
        found.extend(rows.into_iter().map(|model| (E::key(&model), model)));
    }
    let models: Vec<E::Model> = keys.iter().filter_map(|key| found.remove(key)).collect();
    let stale = (keys.len() - models.len()) as u64;
    if stale > 0 {
        metrics::counter!("kxed_search_stale_keys_total", "index" => E::INDEX).increment(stale);
    }
    Ok(Hydrated { models, stale })
}

/// 无法解析成主键类型的 key 不可能存在于表中，按 stale 计数而不是报错。
pub(crate) fn key_value(column_type: &ColumnType, key: &str) -> Result<Option<Value>, SearchError> {
    Ok(match column_type {
        ColumnType::TinyInteger
        | ColumnType::SmallInteger
        | ColumnType::Integer
        | ColumnType::BigInteger
        | ColumnType::TinyUnsigned
        | ColumnType::SmallUnsigned
        | ColumnType::Unsigned => key.parse::<i64>().ok().map(Value::from),
        ColumnType::BigUnsigned => key.parse::<u64>().ok().map(Value::from),
        ColumnType::Char(_) | ColumnType::String(_) | ColumnType::Text => {
            Some(Value::from(key.to_owned()))
        }
        ColumnType::Uuid => Uuid::parse_str(key).ok().map(Value::from),
        _ => {
            return Err(SearchError::unsupported(
                "hydrate supports integer, string and uuid primary keys",
            ))
        }
    })
}
