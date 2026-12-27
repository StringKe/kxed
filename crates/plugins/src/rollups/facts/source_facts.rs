//! 基于多源表声明的默认 `FactFeed` 实现 `SourceFacts`：按 `(updated_at, fact, source_id)` 确定性归并翻页与逐日计数。

use super::decode::{cast_text_expr, decode_fact_row, text_order_expr, text_param_expr};
use super::source_spec::FactSourceSpec;
use super::{FactCountEntry, FactFeed, FactPage, FactPageOptions, FactRecord, SinceCursor};
use crate::rollups::clock::{UtcDay, datetime_to_micros};
use crate::rollups::error::RollupError;
use crate::seaorm::SqlDialect;
use async_trait::async_trait;
use sea_orm::prelude::DateTimeUtc;
use sea_orm::{ConnectionTrait, DatabaseConnection, DbBackend, Statement, Value};
use std::collections::BTreeMap;

/// 按事实名字典序组合多个 `FactSourceSpec` 的通用 `FactFeed`。
#[derive(Clone, Debug, Default)]
pub struct SourceFacts {
    sources: BTreeMap<String, FactSourceSpec>,
}

impl SourceFacts {
    pub fn new() -> Self {
        Self::default()
    }

    /// 登记一类业务事实；名字按字典序参与同更新时刻游标排序。
    pub fn register(
        mut self,
        fact_name: impl Into<String>,
        spec: FactSourceSpec,
    ) -> Result<Self, RollupError> {
        let name = fact_name.into();
        if name.is_empty() || name.contains(':') {
            return Err(RollupError::invalid(
                "fact name must be non-empty and must not contain `:`",
            ));
        }
        self.sources.insert(name, spec);
        Ok(self)
    }

    pub fn len(&self) -> usize {
        self.sources.len()
    }

    pub fn is_empty(&self) -> bool {
        self.sources.is_empty()
    }
}

#[async_trait]
impl FactFeed for SourceFacts {
    async fn list_facts(
        &self,
        db: &DatabaseConnection,
        cutoff: DateTimeUtc,
        options: &FactPageOptions,
    ) -> Result<FactPage, RollupError> {
        options.validate()?;
        let cursor_parts = match &options.since_cursor {
            Some(cursor) => Some((cursor.updated_at, cursor.split_fact_id()?)),
            None => None,
        };
        let backend = db.get_database_backend();
        let per_source_limit = options.limit.saturating_add(1);
        let mut merged: Vec<FactRecord> = Vec::new();

        for (fact_name, spec) in &self.sources {
            let rows = query_source_page(
                db,
                backend,
                fact_name,
                spec,
                cutoff,
                cursor_parts,
                per_source_limit,
            )
            .await?;
            merged.extend(rows);
        }

        merged.sort_by(|left, right| {
            left.updated_at
                .cmp(&right.updated_at)
                .then_with(|| left.fact.cmp(&right.fact))
                .then_with(|| left.source_id.cmp(&right.source_id))
        });

        let has_more = merged.len() > options.limit;
        merged.truncate(options.limit);
        let next_cursor = if has_more {
            match merged.last() {
                Some(last) => Some(SinceCursor::from_fact(
                    last.updated_at,
                    &last.fact,
                    &last.source_id,
                )?),
                None => None,
            }
        } else {
            None
        };
        Ok(FactPage {
            cutoff,
            items: merged,
            next_cursor,
        })
    }

    async fn count_facts(
        &self,
        db: &DatabaseConnection,
        cutoff: DateTimeUtc,
        from_day: UtcDay,
        to_day: UtcDay,
    ) -> Result<Vec<FactCountEntry>, RollupError> {
        if from_day > to_day {
            return Err(RollupError::invalid(format!(
                "fact count range `{from_day}..={to_day}` is inverted"
            )));
        }
        let dialect = crate::seaorm::dialect(db)
            .await
            .map_err(|error| RollupError::database("detect dialect for fact count", &error))?;
        let backend = db.get_database_backend();
        let cutoff_us = datetime_to_micros(cutoff);
        let mut entries = Vec::new();
        for (fact_name, spec) in &self.sources {
            for day in UtcDay::iter_ascending(from_day, to_day) {
                let (day_start, day_end) = day.range_micros();
                let hint = match (dialect, &spec.count_index_hint) {
                    (SqlDialect::MySql | SqlDialect::TiDb, Some(idx)) => {
                        format!(" USE INDEX (`{idx}`)")
                    }
                    _ => String::new(),
                };
                let (p1, p2, p3, p4) = placeholders_4(backend);
                let sql = format!(
                    "SELECT COUNT(*) AS cnt FROM {table}{hint} \
                     WHERE {upd} >= {p1} AND {upd} < {p2} AND {occ} >= {p3} AND {occ} < {p4}",
                    table = spec.table,
                    upd = spec.updated_at_column,
                    occ = spec.occurred_at_column,
                );
                let stmt = Statement::from_sql_and_values(
                    backend,
                    sql,
                    [
                        Value::from(day_start),
                        Value::from(cutoff_us),
                        Value::from(day_start),
                        Value::from(day_end),
                    ],
                );
                let row = db
                    .query_one_raw(stmt)
                    .await
                    .map_err(|error| RollupError::database("count source facts", &error))?;
                let count: i64 = row
                    .map(|r| r.try_get("", "cnt"))
                    .transpose()
                    .map_err(|error| RollupError::database("decode fact count", &error))?
                    .unwrap_or(0);
                entries.push(FactCountEntry {
                    fact: fact_name.clone(),
                    day,
                    count: u64::try_from(count.max(0)).unwrap_or(0),
                });
            }
        }
        Ok(entries)
    }
}

async fn query_source_page(
    db: &DatabaseConnection,
    backend: DbBackend,
    fact_name: &str,
    spec: &FactSourceSpec,
    cutoff: DateTimeUtc,
    cursor: Option<(DateTimeUtc, Option<(&str, &str)>)>,
    limit: usize,
) -> Result<Vec<FactRecord>, RollupError> {
    let amount_expr = spec.amount_column.as_deref().unwrap_or("NULL");
    let currency_expr = spec.currency_column.as_deref().unwrap_or("NULL");
    let voided_expr = spec.voided_column.as_deref().unwrap_or("0");

    let mut params: Vec<Value> = Vec::new();
    let mut where_parts: Vec<String> = Vec::new();
    let push_param = |params: &mut Vec<Value>, val: Value| -> String {
        params.push(val);
        placeholder(backend, params.len())
    };

    let p_cutoff = push_param(&mut params, Value::from(datetime_to_micros(cutoff)));
    where_parts.push(format!("{} < {p_cutoff}", spec.updated_at_column));

    let source_id_select = cast_text_expr(backend, &spec.id_column);
    let member_id_select = cast_text_expr(backend, &spec.member_id_column);
    let source_id_order = text_order_expr(backend, &spec.id_column);

    if let Some((since_at, fact_id)) = cursor {
        let since_us = datetime_to_micros(since_at);
        match fact_id {
            None => {
                let p = push_param(&mut params, Value::from(since_us));
                where_parts.push(format!("{} >= {p}", spec.updated_at_column));
            }
            Some((cursor_fact, cursor_source_id)) => {
                if fact_name < cursor_fact {
                    let p = push_param(&mut params, Value::from(since_us));
                    where_parts.push(format!("{} > {p}", spec.updated_at_column));
                } else if fact_name > cursor_fact {
                    let p = push_param(&mut params, Value::from(since_us));
                    where_parts.push(format!("{} >= {p}", spec.updated_at_column));
                } else {
                    let p1 = push_param(&mut params, Value::from(since_us));
                    let p2 = push_param(&mut params, Value::from(since_us));
                    let p3 = push_param(&mut params, Value::from(cursor_source_id.to_owned()));
                    let p3_cmp = text_param_expr(backend, &p3);
                    where_parts.push(format!(
                        "({upd} > {p1} OR ({upd} = {p2} AND {source_id_order} > {p3_cmp}))",
                        upd = spec.updated_at_column,
                    ));
                }
            }
        }
    }

    let sql = format!(
        "SELECT {source_id_select} AS source_id, {member_id_select} AS member_id, \
         {upd} AS updated_at, {occ} AS occurred_at, \
         {amount_expr} AS amount, {currency_expr} AS currency, {voided_expr} AS voided \
         FROM {table} WHERE {where_clause} \
         ORDER BY {upd} ASC, {source_id_order} ASC LIMIT {limit}",
        upd = spec.updated_at_column,
        occ = spec.occurred_at_column,
        table = spec.table,
        where_clause = where_parts.join(" AND "),
    );
    let stmt = Statement::from_sql_and_values(backend, sql, params);
    let rows = db
        .query_all_raw(stmt)
        .await
        .map_err(|error| RollupError::database("list source facts", &error))?;
    rows.iter()
        .map(|row| decode_fact_row(row, fact_name, spec))
        .collect()
}

fn placeholder(backend: DbBackend, index: usize) -> String {
    match backend {
        DbBackend::Postgres => format!("${index}"),
        _ => "?".to_owned(),
    }
}

fn placeholders_4(backend: DbBackend) -> (&'static str, &'static str, &'static str, &'static str) {
    match backend {
        DbBackend::Postgres => ("$1", "$2", "$3", "$4"),
        _ => ("?", "?", "?", "?"),
    }
}
