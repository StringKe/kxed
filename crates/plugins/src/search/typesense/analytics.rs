use super::{TypesenseEngine, filter};
use crate::analytics::{
    AnalyticsEngine, AnalyticsQuery, AnalyticsRows, Dimension, MAX_ANALYTICS_ROWS, Metric,
};
use crate::search::{SearchError, SortOrder};
use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Typesense 按计数取前 N 个 facet 值；取回全部候选再按查询排序截断，结果集合才与数据库引擎一致。
const MAX_FACET_VALUES: u32 = MAX_ANALYTICS_ROWS + 1;

#[derive(Serialize)]
struct FacetParams {
    q: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    filter_by: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    facet_by: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_facet_values: Option<u32>,
    limit: u32,
}

#[derive(Deserialize)]
struct FacetSearchResponse {
    found: u64,
    #[serde(default)]
    facet_counts: Vec<FacetCount>,
}

#[derive(Deserialize)]
struct FacetCount {
    field_name: String,
    #[serde(default)]
    counts: Vec<FacetValueCount>,
    #[serde(default)]
    stats: Option<FacetStats>,
}

#[derive(Deserialize)]
struct FacetValueCount {
    value: String,
    count: u64,
}

#[derive(Deserialize)]
struct FacetStats {
    #[serde(default)]
    min: Option<f64>,
    #[serde(default)]
    max: Option<f64>,
    #[serde(default)]
    sum: Option<f64>,
    #[serde(default)]
    avg: Option<f64>,
}

enum Plan<'a> {
    /// 单字段分组计数：对应 `facet_by=<field>` 的 `counts` 数组。
    Group(&'a str),
    /// 0 维聚合：Count 读 `found`，Sum/Avg/Min/Max 读对应字段 facet 的 `stats`。
    Stats,
}

impl AnalyticsEngine for TypesenseEngine {
    async fn analyze(&self, query: &AnalyticsQuery) -> Result<AnalyticsRows, SearchError> {
        query.validate(MAX_ANALYTICS_ROWS)?;
        let plan = plan_of(query)?;
        let facet_fields = facet_fields(query, &plan);
        let params = FacetParams {
            q: "*",
            filter_by: filter::expression(query.all_filters())?,
            facet_by: (!facet_fields.is_empty()).then(|| facet_fields.join(",")),
            max_facet_values: matches!(&plan, Plan::Group(_)).then_some(MAX_FACET_VALUES),
            limit: 0,
        };
        let path = format!(
            "collections/{}/documents/search",
            self.name(query.source().index())
        );
        let builder = self.request(Method::GET, &path)?.query(&params);
        let reply = self
            .http
            .raw::<FacetSearchResponse>(builder, "analyze")
            .await?;
        let response = reply.ok(&self.http, "analyze")?;
        let mut rows = match plan {
            Plan::Group(field) => group_rows(&response, field),
            Plan::Stats => vec![stats_row(&response, query.metrics())],
        };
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

fn plan_of(query: &AnalyticsQuery) -> Result<Plan<'_>, SearchError> {
    let unsupported = || {
        SearchError::unsupported(
            "Typesense only supports one facet grouped count, or Count/Sum/Avg/Min/Max stats without grouping",
        )
    };
    if !query.havings().is_empty() {
        return Err(unsupported());
    }
    match query.dimensions() {
        [] if !query.metrics().is_empty()
            && !query
                .metrics()
                .iter()
                .any(|metric| matches!(metric, Metric::CountDistinct(_))) =>
        {
            Ok(Plan::Stats)
        }
        [Dimension::Field(field)] if matches!(query.metrics(), [Metric::Count]) => {
            Ok(Plan::Group(field))
        }
        _ => Err(unsupported()),
    }
}

fn facet_fields(query: &AnalyticsQuery, plan: &Plan<'_>) -> Vec<String> {
    match plan {
        Plan::Group(field) => vec![(*field).to_owned()],
        Plan::Stats => {
            let mut fields: Vec<String> = query
                .metrics()
                .iter()
                .filter_map(Metric::source_field)
                .map(str::to_owned)
                .collect();
            fields.sort_unstable();
            fields.dedup();
            fields
        }
    }
}

fn group_rows(response: &FacetSearchResponse, field: &str) -> Vec<Vec<Value>> {
    let mut rows: Vec<Vec<Value>> = response
        .facet_counts
        .iter()
        .find(|facet| facet.field_name == field)
        .into_iter()
        .flat_map(|facet| &facet.counts)
        .map(|entry| vec![Value::String(entry.value.clone()), Value::from(entry.count)])
        .collect();
    rows.sort_by(|left, right| left[0].as_str().cmp(&right[0].as_str()));
    rows
}

fn stats_row(response: &FacetSearchResponse, metrics: &[Metric]) -> Vec<Value> {
    metrics
        .iter()
        .map(|metric| match metric {
            Metric::Count => Value::from(response.found),
            Metric::Sum(field) => stat(response, field, |s| s.sum),
            Metric::Avg(field) => stat(response, field, |s| s.avg),
            Metric::Min(field) => stat(response, field, |s| s.min),
            Metric::Max(field) => stat(response, field, |s| s.max),
            Metric::CountDistinct(_) => Value::Null,
        })
        .collect()
}

fn stat(
    response: &FacetSearchResponse,
    field: &str,
    pick: fn(&FacetStats) -> Option<f64>,
) -> Value {
    response
        .facet_counts
        .iter()
        .find(|facet| facet.field_name == field)
        .and_then(|facet| facet.stats.as_ref())
        .and_then(pick)
        .map_or(Value::Null, Value::from)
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
    match (left.as_f64(), right.as_f64()) {
        (Some(left), Some(right)) => left
            .partial_cmp(&right)
            .unwrap_or(std::cmp::Ordering::Equal),
        _ => left
            .as_str()
            .unwrap_or_default()
            .cmp(right.as_str().unwrap_or_default()),
    }
}
