use super::mapping::field_path;
use super::query::{bool_query, SEARCH};
use super::{rows, Cluster};
use crate::analytics::{
    AnalyticsQuery, AnalyticsRows, Dimension, Interval, Metric, MAX_ANALYTICS_ROWS,
};
use crate::search::{IndexSchema, SearchError};
use reqwest::Method;
use serde_json::{json, Map, Value};

const PAGE_GROUPS: u32 = 1_000;
/// 需要全量排序或 having 时最多扫描的分组数，超过即拒绝而不是返回顺序不可信的部分结果。
const MAX_SCAN_GROUPS: usize = 1_000_000;
/// cardinality 的精确阈值上限；基数低于它时结果精确，高于它时是 HyperLogLog++ 近似值。
const PRECISION_THRESHOLD: u32 = 40_000;
const BUCKET_FORMAT: &str = "yyyy-MM-dd'T'HH:mm:ss'Z'";

impl Cluster {
    /// 有维度时用 composite 聚合按维度升序分页取全部分组，having、排序与截断在进程内完成，结果与 SQL `GROUP BY` 一致且精确；无排序时凑够 limit + 1 行即停止翻页。
    pub(crate) async fn analyze(
        &self,
        query: &AnalyticsQuery,
    ) -> Result<AnalyticsRows, SearchError> {
        query.validate(MAX_ANALYTICS_ROWS)?;
        let schema = query.source();
        let physical = self.physical(schema.index())?;
        let filter = bool_query(schema, "", query.all_filters())?;
        let metric_aggs = metric_aggs(schema, query.metrics());
        let path = format!("{physical}/{SEARCH}");
        if query.dimensions().is_empty() {
            let mut body = json!({
                "size": 0,
                "track_total_hits": true,
                "query": filter,
            });
            if !metric_aggs.is_empty() {
                body["aggs"] = Value::Object(metric_aggs);
            }
            let response = self.aggregate(&path, &body, schema.index()).await?;
            let count = response["hits"]["total"]["value"].as_u64().unwrap_or(0);
            let row = metric_values(query.metrics(), &response["aggregations"], count);
            let rows = if rows::keep(query, &row) {
                vec![row]
            } else {
                Vec::new()
            };
            return Ok(rows::finish(query, rows));
        }
        let early_stop = query.orders().is_empty();
        let limit = query.row_limit() as usize;
        let sources = sources(schema, query.dimensions());
        let mut after: Option<Value> = None;
        let mut scanned = 0_usize;
        let mut kept = Vec::new();
        loop {
            let mut composite = json!({"size": PAGE_GROUPS, "sources": sources});
            if let Some(after) = after.take() {
                composite["after"] = after;
            }
            let mut groups = json!({ "composite": composite });
            if !metric_aggs.is_empty() {
                groups["aggs"] = Value::Object(metric_aggs.clone());
            }
            let body = json!({
                "size": 0,
                "track_total_hits": false,
                "query": filter,
                "aggs": {"groups": groups},
            });
            let mut response = self.aggregate(&path, &body, schema.index()).await?;
            let groups = response
                .pointer_mut("/aggregations/groups")
                .map(Value::take)
                .unwrap_or_default();
            let buckets = groups["buckets"].as_array().cloned().unwrap_or_default();
            if buckets.is_empty() {
                break;
            }
            scanned += buckets.len();
            if scanned > MAX_SCAN_GROUPS {
                return Err(SearchError::invalid(format!(
                    "analytics query spans more than {MAX_SCAN_GROUPS} groups; narrow the filters"
                )));
            }
            for bucket in &buckets {
                let mut row: Vec<Value> = (0..query.dimensions().len())
                    .map(|index| bucket["key"][format!("d{index}")].clone())
                    .collect();
                let count = bucket["doc_count"].as_u64().unwrap_or(0);
                row.extend(metric_values(query.metrics(), bucket, count));
                if rows::keep(query, &row) {
                    kept.push(row);
                }
            }
            if early_stop && kept.len() > limit {
                break;
            }
            match groups.get("after_key") {
                Some(key) if !key.is_null() => after = Some(key.clone()),
                _ => break,
            }
        }
        Ok(rows::finish(query, kept))
    }

    async fn aggregate(&self, path: &str, body: &Value, index: &str) -> Result<Value, SearchError> {
        let reply = self
            .http
            .json::<Value, Value>(Method::POST, path, Some(body), "aggregate")
            .await?;
        let response = self.read_reply(reply, index, "aggregate")?;
        let failed = response.pointer("/_shards/failed").and_then(Value::as_u64);
        self.complete_shards(failed.unwrap_or(0), "aggregate")?;
        Ok(response)
    }
}

/// 缺值文档进入 null 分组，与 SQL `GROUP BY` 对 NULL 的处理一致。
fn sources(schema: &IndexSchema, dimensions: &[Dimension]) -> Vec<Value> {
    dimensions
        .iter()
        .enumerate()
        .map(|(index, dimension)| {
            let source = match dimension {
                Dimension::Field(field) => json!({"terms": {
                    "field": field_path(schema, field),
                    "missing_bucket": true,
                }}),
                Dimension::TimeBucket { field, interval } => json!({"date_histogram": {
                    "field": field_path(schema, field),
                    "calendar_interval": calendar_interval(*interval),
                    "time_zone": "UTC",
                    "format": BUCKET_FORMAT,
                    "missing_bucket": true,
                }}),
            };
            json!({ format!("d{index}"): source })
        })
        .collect()
}

/// 周桶从周一开始，与 `Interval::Week` 的合同一致。
fn calendar_interval(interval: Interval) -> &'static str {
    match interval {
        Interval::Minute => "1m",
        Interval::Hour => "1h",
        Interval::Day => "1d",
        Interval::Week => "1w",
        Interval::Month => "1M",
    }
}

/// `sum` 在没有值时返回 0，另加 `value_count` 判断是否为 null。
fn metric_aggs(schema: &IndexSchema, metrics: &[Metric]) -> Map<String, Value> {
    let mut aggs = Map::new();
    for (index, metric) in metrics.iter().enumerate() {
        let Some(field) = metric.source_field() else {
            continue;
        };
        let field = field_path(schema, field);
        let agg = match metric {
            Metric::Count => continue,
            Metric::CountDistinct(_) => json!({"cardinality": {
                "field": field,
                "precision_threshold": PRECISION_THRESHOLD,
            }}),
            Metric::Sum(_) => {
                aggs.insert(
                    format!("m{index}_n"),
                    json!({"value_count": {"field": field}}),
                );
                json!({"sum": {"field": field}})
            }
            Metric::Avg(_) => json!({"avg": {"field": field}}),
            Metric::Min(_) => json!({"min": {"field": field}}),
            Metric::Max(_) => json!({"max": {"field": field}}),
        };
        aggs.insert(format!("m{index}"), agg);
    }
    aggs
}

fn metric_values(metrics: &[Metric], container: &Value, count: u64) -> Vec<Value> {
    metrics
        .iter()
        .enumerate()
        .map(|(index, metric)| {
            let value = container[format!("m{index}")]["value"].as_f64();
            match metric {
                Metric::Count => json!(count),
                Metric::CountDistinct(_) => json!(value.unwrap_or(0.0) as u64),
                Metric::Sum(_) => {
                    let present = container[format!("m{index}_n")]["value"].as_f64();
                    match present {
                        Some(n) if n > 0.0 => value.map_or(Value::Null, Value::from),
                        _ => Value::Null,
                    }
                }
                Metric::Avg(_) | Metric::Min(_) | Metric::Max(_) => {
                    value.map_or(Value::Null, Value::from)
                }
            }
        })
        .collect()
}
