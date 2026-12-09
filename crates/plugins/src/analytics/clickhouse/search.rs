use super::client::{text_cell, Params};
use super::columns::{ident, KEY};
use super::filter::{conditions, text_condition};
use super::ClickHouseEngine;
use crate::search::{
    IndexSchema, SearchError, SearchHits, SearchRequest, SortOrder, Total, MAX_LIMIT,
};
use std::time::Instant;

impl ClickHouseEngine {
    /// 总数另发一条 `count()`；首页不满一页时直接用页内条数，省掉这次扫描。
    pub(super) async fn run_search(
        &self,
        schema: &IndexSchema,
        request: &SearchRequest,
    ) -> Result<SearchHits, SearchError> {
        let started = Instant::now();
        request.validate(schema, MAX_LIMIT)?;
        let table = self.table(schema.index())?;
        let mut params = Params::default();
        let mut filters = conditions(schema, request.all_filters(), &mut params)?;
        if let Some(text) = text_condition(schema, request.query_text(), &mut params)? {
            filters.push(text);
        }
        let predicate = filters.join(" AND ");
        let mut order = Vec::with_capacity(request.sorts().len() + 1);
        for sort in request.sorts() {
            let direction = match sort.order {
                SortOrder::Asc => "ASC",
                SortOrder::Desc => "DESC",
            };
            order.push(format!("{} {direction}", ident(&sort.field)?));
        }
        order.push(format!("`{KEY}` ASC"));
        let page = format!(
            "SELECT `{KEY}` FROM {table} FINAL WHERE {predicate} ORDER BY {} LIMIT {} OFFSET {}",
            order.join(", "),
            request.limit(),
            request.offset()
        );
        let count = format!("SELECT count() FROM {table} FINAL WHERE {predicate}");
        let index = schema.index();
        let rows = self.select(index, page, params.clone(), "search").await?;
        let keys: Vec<String> = rows
            .rows
            .iter()
            .filter_map(|row| row.first().and_then(text_cell))
            .collect();
        let short_first_page = request.offset() == 0 && keys.len() < request.limit() as usize;
        let total = if short_first_page {
            keys.len() as u64
        } else {
            let rows = self.select(index, count, params, "search count").await?;
            rows.rows
                .first()
                .and_then(|row| row.first())
                .and_then(serde_json::Value::as_u64)
                .ok_or_else(|| {
                    SearchError::Engine("clickhouse search count returned no row".into())
                })?
        };
        Ok(SearchHits {
            keys,
            total: Total::Exact(total),
            took: started.elapsed(),
        })
    }
}
