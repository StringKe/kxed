use super::mapping::field_path;
use super::{missing_index, Cluster};
use crate::search::http::Reply;
use crate::search::{
    Filter, FilterValue, IndexSchema, SearchError, SearchHits, SearchRequest, SortOrder, Total,
    MAX_LIMIT,
};
use kxed_utils::log_gate::LogWindow;
use reqwest::{Method, StatusCode};
use serde::Deserialize;
use serde_json::{json, Value};
use std::ops::Bound;
use std::time::Instant;

/// 有分片失败时集群返回错误而不是缺分片的部分结果。
pub(super) const SEARCH: &str = "_search?allow_partial_search_results=false";

#[derive(Deserialize)]
struct SearchResponse {
    #[serde(rename = "_shards", default)]
    shards: Shards,
    hits: Hits,
}

#[derive(Default, Deserialize)]
struct Shards {
    #[serde(default)]
    failed: u64,
}

#[derive(Deserialize)]
struct Hits {
    total: Option<TotalHits>,
    hits: Vec<Hit>,
}

#[derive(Deserialize)]
struct TotalHits {
    value: u64,
    relation: String,
}

#[derive(Deserialize)]
struct Hit {
    #[serde(rename = "_id")]
    id: String,
}

impl Cluster {
    pub(crate) async fn search(
        &self,
        schema: &IndexSchema,
        request: &SearchRequest,
    ) -> Result<SearchHits, SearchError> {
        let started = Instant::now();
        request.validate(schema, MAX_LIMIT)?;
        let physical = self.physical(schema.index())?;
        let text = request.query_text();
        let mut sort: Vec<Value> = request
            .sorts()
            .iter()
            .map(|sort| {
                let order = match sort.order {
                    SortOrder::Asc => "asc",
                    SortOrder::Desc => "desc",
                };
                json!({ field_path(schema, &sort.field): {
                    "order": order,
                    "missing": "_last",
                    "unmapped_type": "keyword"
                }})
            })
            .collect();
        if !text.is_empty() {
            sort.push(json!("_score"));
        }
        let track_total_hits = match self.options.track_total_hits {
            Some(limit) => json!(limit),
            None => json!(true),
        };
        let body = json!({
            "query": bool_query(schema, text, request.all_filters())?,
            "sort": sort,
            "from": request.offset(),
            "size": request.limit(),
            "_source": false,
            "track_total_hits": track_total_hits,
        });
        let path = format!("{physical}/{SEARCH}");
        let reply = self
            .http
            .json::<Value, SearchResponse>(Method::POST, &path, Some(&body), "search")
            .await?;
        let response = self.read_reply(reply, schema.index(), "search")?;
        self.complete_shards(response.shards.failed, "search")?;
        let total = match response.hits.total {
            Some(total) if total.relation == "eq" => Total::Exact(total.value),
            Some(total) => Total::AtLeast(total.value),
            None => Total::Unknown,
        };
        Ok(SearchHits {
            keys: response.hits.hits.into_iter().map(|hit| hit.id).collect(),
            total,
            took: started.elapsed(),
        })
    }

    /// 索引不存在说明调用方未 `ensure_index`，与 `MemoryEngine` 一样按 `InvalidRequest` 返回，不以空结果掩盖漏建索引；索引自身更小的 `max_result_window` 同样是请求越界。
    pub(super) fn read_reply<T>(
        &self,
        reply: Reply<T>,
        index: &str,
        operation: &'static str,
    ) -> Result<T, SearchError> {
        match reply {
            Reply::NotFound => Err(missing_index(index)),
            Reply::Status(StatusCode::BAD_REQUEST, text)
                if text.contains("Result window is too large") =>
            {
                Err(SearchError::invalid(
                    "offset + limit exceeds the index max_result_window",
                ))
            }
            other => other.ok(&self.http, operation),
        }
    }

    /// 集群或代理忽略了 `allow_partial_search_results=false` 时仍可能回 200 加分片失败，缺分片的结果不当作完整结果返回。
    pub(super) fn complete_shards(
        &self,
        failed: u64,
        operation: &'static str,
    ) -> Result<(), SearchError> {
        if failed == 0 {
            return Ok(());
        }
        static GATE: LogWindow = LogWindow::default_window();
        if let Some(suppressed) = GATE.admit_now() {
            tracing::warn!(
                engine = self.http.engine(),
                operation,
                failed,
                suppressed,
                "search engine returned results with failed shards"
            );
        }
        Err(SearchError::Unavailable)
    }
}

/// 全文进入 `must` 参与打分；scope 与业务过滤进入 `filter`，只做布尔裁剪不影响相关度。
pub(super) fn bool_query<'a>(
    schema: &IndexSchema,
    text: &str,
    filters: impl Iterator<Item = &'a Filter>,
) -> Result<Value, SearchError> {
    let mut must = Vec::new();
    if !text.is_empty() && schema.searchable_fields().is_empty() {
        must.push(json!({"match_none": {}}));
    } else if !text.is_empty() {
        must.push(json!({"multi_match": {
            "query": text,
            "fields": schema.searchable_fields(),
            "type": "cross_fields",
            "operator": "and",
        }}));
    }
    let filter = filters
        .map(|filter| filter_clause(schema, filter))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(json!({"bool": {"must": must, "filter": filter}}))
}

fn filter_clause(schema: &IndexSchema, filter: &Filter) -> Result<Value, SearchError> {
    let field = field_path(schema, filter.field());
    Ok(match filter {
        Filter::Eq(_, value) => json!({"term": { field: filter_value(value)? }}),
        Filter::In(_, values) => {
            let values = values
                .iter()
                .map(filter_value)
                .collect::<Result<Vec<_>, _>>()?;
            json!({"terms": { field: values }})
        }
        Filter::Range { lower, upper, .. } => {
            let mut range = serde_json::Map::new();
            match lower {
                Bound::Included(value) => range.insert("gte".into(), filter_value(value)?),
                Bound::Excluded(value) => range.insert("gt".into(), filter_value(value)?),
                Bound::Unbounded => None,
            };
            match upper {
                Bound::Included(value) => range.insert("lte".into(), filter_value(value)?),
                Bound::Excluded(value) => range.insert("lt".into(), filter_value(value)?),
                Bound::Unbounded => None,
            };
            if range.is_empty() {
                json!({"exists": {"field": field}})
            } else {
                json!({"range": { field: range }})
            }
        }
    })
}

pub(super) fn filter_value(value: &FilterValue) -> Result<Value, SearchError> {
    Ok(match value {
        FilterValue::Bool(value) => json!(value),
        FilterValue::Int(value) => json!(value),
        FilterValue::Float(value) if value.is_finite() => json!(value),
        FilterValue::Float(_) => return Err(SearchError::invalid("filter values must be finite")),
        FilterValue::Text(value) => json!(value),
    })
}
