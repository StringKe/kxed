use super::{filter, MeilisearchEngine};
use crate::analytics::{
    AnalyticsEngine, AnalyticsQuery, AnalyticsRows, Dimension, Metric, MAX_ANALYTICS_ROWS,
};
use crate::search::{SearchError, SortOrder};
use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;

#[derive(Serialize)]
struct FacetBody<'a> {
    q: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    filter: Option<String>,
    limit: u32,
    facets: [&'a str; 1],
}

#[derive(Deserialize)]
struct FacetResponse {
    #[serde(rename = "facetDistribution", default)]
    facet_distribution: HashMap<String, HashMap<String, u64>>,
}

impl AnalyticsEngine for MeilisearchEngine {
    async fn analyze(&self, query: &AnalyticsQuery) -> Result<AnalyticsRows, SearchError> {
        query.validate(MAX_ANALYTICS_ROWS)?;
        let field = single_group_count(query)?;
        let body = FacetBody {
            q: "",
            filter: filter::expression(query.all_filters()),
            limit: 0,
            facets: [field],
        };
        let path = format!("indexes/{}/search", self.uid(query.source().index()));
        let reply = self
            .http
            .json::<_, FacetResponse>(Method::POST, &path, Some(&body), "analyze")
            .await?;
        let response = reply.ok(&self.http, "analyze")?;
        let mut rows: Vec<Vec<Value>> = response
            .facet_distribution
            .get(field)
            .into_iter()
            .flatten()
            .map(|(value, count)| vec![Value::String(value.clone()), Value::from(*count)])
            .collect();
        rows.sort_by(|left, right| left[0].as_str().cmp(&right[0].as_str()));
        apply_order(&mut rows, query);
        let limit = query.row_limit() as usize;
        let truncated = rows.len() > limit;
        rows.truncate(limit);
        Ok(AnalyticsRows {
            columns: AnalyticsRows::columns_of(query),
            rows,
            truncated,
        })
    }
}

/// 只承认"单字段分组 + Count"：没有 having、没有 count-distinct/sum/avg/min/max，维度也不能是时间分桶，因为 Meilisearch 的聚合能力仅限于 facet 分布。
fn single_group_count(query: &AnalyticsQuery) -> Result<&str, SearchError> {
    let unsupported = || {
        SearchError::unsupported("Meilisearch only supports one facet dimension grouped by Count")
    };
    if !query.havings().is_empty() || !matches!(query.metrics(), [Metric::Count]) {
        return Err(unsupported());
    }
    match query.dimensions() {
        [Dimension::Field(field)] => Ok(field.as_str()),
        _ => Err(unsupported()),
    }
}

/// 多个 order_by 按稳定排序从最低优先级往最高优先级依次应用，最后一次 sort 决定主排序键。
fn apply_order(rows: &mut [Vec<Value>], query: &AnalyticsQuery) {
    let columns = query.column_names();
    for order in query.orders().iter().rev() {
        let Some(index) = columns.iter().position(|column| *column == order.column) else {
            continue;
        };
        rows.sort_by(|left, right| {
            let ordering = compare(&left[index], &right[index]);
            match order.order {
                SortOrder::Asc => ordering,
                SortOrder::Desc => ordering.reverse(),
            }
        });
    }
}

fn compare(left: &Value, right: &Value) -> std::cmp::Ordering {
    match (left.as_u64(), right.as_u64()) {
        (Some(left), Some(right)) => left.cmp(&right),
        _ => left
            .as_str()
            .unwrap_or_default()
            .cmp(right.as_str().unwrap_or_default()),
    }
}
