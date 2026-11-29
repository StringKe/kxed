//! 逐格差异比对（复用 `kxed_utils::algo::diff_keyed_maps`）与四方言批量 Upsert 写入。

use crate::rollups::error::RollupError;
use crate::rollups::model::{RollupKey, RollupMeasures, RollupSlice};
use kxed_utils::algo::{chunk_by_count, diff_keyed_maps};
use sea_orm::sea_query::{
    MysqlQueryBuilder, OnConflict, PostgresQueryBuilder, Query, SimpleExpr, SqliteQueryBuilder,
};
use sea_orm::{
    ConnectionTrait, DbBackend, EntityName, EntityTrait, QueryFilter, QuerySelect, QueryTrait,
    Statement, Value,
};
use std::collections::BTreeMap;

/// 单条批量 INSERT 语句的默认最大行数，避免触及 SQLite / PostgreSQL 绑定参数上限。
const MAX_ROWS_PER_STATEMENT: usize = 200;

/// 汇总表的单条类型擦除待写行，支持跨表汇聚后按 `max_rows_per_tx` 统一分批提交。
#[derive(Clone, Debug)]
pub(crate) struct StagedRow {
    pub(crate) table: String,
    pub(crate) key_columns: Vec<String>,
    pub(crate) measure_columns: Vec<String>,
    pub(crate) values: Vec<Value>,
}

/// 逐格比较重算前后的键值映射，生成最小变更集：
/// 新增非零格写入，变动格更新，消失的非零旧格写回默认零值，无变化的格完全跳过。
pub fn compute_cell_diff<K, M>(old: &BTreeMap<K, M>, new: &BTreeMap<K, M>) -> Vec<(K, M)>
where
    K: RollupKey,
    M: RollupMeasures,
{
    let zero = M::zero();
    let diff = diff_keyed_maps(old, new);
    let mut writes = Vec::with_capacity(diff.change_count());
    for (key, value) in diff.inserted {
        if value != zero {
            writes.push((key, value));
        }
    }
    for (key, value) in diff.updated {
        writes.push((key, value));
    }
    for key in diff.deleted {
        if let Some(old_val) = old.get(&key) {
            if *old_val != zero {
                writes.push((key, zero.clone()));
            }
        }
    }
    writes
}

/// 将强类型待写行编码为类型擦除的 `StagedRow` 列表。
pub(crate) fn stage_rows<K, M>(rows: Vec<(K, M)>) -> Vec<StagedRow>
where
    K: RollupKey,
    M: RollupMeasures<Entity = K::Entity>,
{
    use sea_orm::IdenStatic as _;
    let table = K::table_name().to_owned();
    let key_columns: Vec<String> = K::COLUMNS
        .iter()
        .map(|col| col.as_str().to_owned())
        .collect();
    let measure_columns: Vec<String> = M::COLUMNS
        .iter()
        .map(|col| col.as_str().to_owned())
        .collect();
    rows.into_iter()
        .map(|(key, measures)| {
            let mut values = Vec::with_capacity(key_columns.len() + measure_columns.len());
            for (_, val) in key.to_column_values() {
                values.push(val);
            }
            for (_, val) in measures.to_column_values() {
                values.push(val);
            }
            StagedRow {
                table: table.clone(),
                key_columns: key_columns.clone(),
                measure_columns: measure_columns.clone(),
                values,
            }
        })
        .collect()
}

/// 按 `Slice::batch_conditions`（每批 200 片）读取汇总表现存的键值映射。
pub async fn load_existing_rows<K, M, S, C>(
    conn: &C,
    slices: &[S],
) -> Result<BTreeMap<K, M>, RollupError>
where
    K: RollupKey,
    M: RollupMeasures<Entity = K::Entity>,
    S: RollupSlice<Entity = K::Entity>,
    C: ConnectionTrait,
{
    if slices.is_empty() {
        return Ok(BTreeMap::new());
    }
    let mut map = BTreeMap::new();
    for condition in S::batch_conditions(slices) {
        let mut select = K::Entity::find().select_only();
        for col in K::COLUMNS {
            select = select.column(*col);
        }
        for col in M::COLUMNS {
            select = select.column(*col);
        }
        let rows = select.filter(condition).build(conn.get_database_backend());
        let results = conn
            .query_all_raw(rows)
            .await
            .map_err(|error| RollupError::database("load existing rollup cells", &error))?;
        for row in &results {
            let key = K::from_query_result(row)
                .map_err(|error| RollupError::database("decode rollup key", &error))?;
            let measures = M::from_query_result(row)
                .map_err(|error| RollupError::database("decode rollup measures", &error))?;
            map.insert(key, measures);
        }
    }
    Ok(map)
}

/// 使用 SeaQuery 方言 Upsert 将一批强类型变更行写入汇总表。
pub async fn upsert_typed_rows_within<K, M, C>(
    conn: &C,
    rows: &[(K, M)],
) -> Result<u64, RollupError>
where
    K: RollupKey,
    M: RollupMeasures<Entity = K::Entity>,
    C: ConnectionTrait,
{
    if rows.is_empty() {
        return Ok(0);
    }
    let backend = conn.get_database_backend();
    let table = K::Entity::default();
    let mut written = 0u64;
    for chunk in chunk_by_count(rows, MAX_ROWS_PER_STATEMENT) {
        let mut all_cols = Vec::with_capacity(K::COLUMNS.len() + M::COLUMNS.len());
        all_cols.extend_from_slice(K::COLUMNS);
        all_cols.extend_from_slice(M::COLUMNS);
        let mut insert = Query::insert();
        insert.into_table(table.table_ref());
        insert.columns(all_cols);
        for (key, measures) in chunk {
            let mut vals: Vec<SimpleExpr> = Vec::with_capacity(K::COLUMNS.len() + M::COLUMNS.len());
            for (_, v) in key.to_column_values() {
                vals.push(v.into());
            }
            for (_, v) in measures.to_column_values() {
                vals.push(v.into());
            }
            insert.values_panic(vals);
        }
        insert.on_conflict(
            OnConflict::columns(K::COLUMNS.iter().copied())
                .update_columns(M::COLUMNS.iter().copied())
                .to_owned(),
        );
        let stmt = build_insert_statement(backend, &insert);
        conn.execute_raw(stmt)
            .await
            .map_err(|error| RollupError::database("upsert rollup cells", &error))?;
        written = written.saturating_add(chunk.len() as u64);
    }
    Ok(written)
}

/// 在当前写事务内将一批类型擦除的 `StagedRow` 按表分组并批量 Upsert。
pub(crate) async fn execute_staged_batch_within<C: ConnectionTrait>(
    conn: &C,
    rows: &[StagedRow],
) -> Result<(), RollupError> {
    use sea_orm::sea_query::Alias;
    if rows.is_empty() {
        return Ok(());
    }
    let backend = conn.get_database_backend();
    let mut by_table: BTreeMap<&str, Vec<&StagedRow>> = BTreeMap::new();
    for row in rows {
        by_table.entry(row.table.as_str()).or_default().push(row);
    }
    for (table, group) in by_table {
        let first = group[0];
        let key_aliases: Vec<Alias> = first.key_columns.iter().map(Alias::new).collect();
        let measure_aliases: Vec<Alias> = first.measure_columns.iter().map(Alias::new).collect();
        let mut all_aliases = Vec::with_capacity(key_aliases.len() + measure_aliases.len());
        all_aliases.extend(key_aliases.clone());
        all_aliases.extend(measure_aliases.clone());

        for chunk in chunk_by_count(&group, MAX_ROWS_PER_STATEMENT) {
            let mut insert = Query::insert();
            insert
                .into_table(Alias::new(table))
                .columns(all_aliases.clone());
            for row in chunk {
                let exprs: Vec<SimpleExpr> = row.values.iter().cloned().map(Into::into).collect();
                insert.values_panic(exprs);
            }
            insert.on_conflict(
                OnConflict::columns(key_aliases.clone())
                    .update_columns(measure_aliases.clone())
                    .to_owned(),
            );
            let stmt = build_insert_statement(backend, &insert);
            conn.execute_raw(stmt)
                .await
                .map_err(|error| RollupError::database("upsert staged rollup rows", &error))?;
        }
    }
    Ok(())
}

/// 构造适配四库方言的 Upsert SQL（PostgreSQL/SQLite 走 `ON CONFLICT DO UPDATE`，MySQL/TiDB 走 `ON DUPLICATE KEY UPDATE`）。
pub fn build_insert_statement(
    backend: DbBackend,
    insert: &sea_orm::sea_query::InsertStatement,
) -> Statement {
    let (sql, values) = match backend {
        DbBackend::Postgres => insert.build(PostgresQueryBuilder),
        DbBackend::MySql => insert.build(MysqlQueryBuilder),
        DbBackend::Sqlite => insert.build(SqliteQueryBuilder),
        _ => insert.build(SqliteQueryBuilder),
    };
    Statement::from_sql_and_values(backend, sql, values)
}
