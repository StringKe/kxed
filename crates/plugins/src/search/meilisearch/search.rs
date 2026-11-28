use super::{filter, value_key, MeilisearchEngine};
use crate::search::http::HttpClient;
use crate::search::{
    IndexSchema, SearchEngine, SearchError, SearchHits, SearchRequest, Total, MAX_LIMIT, MAX_WINDOW,
};
use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::Instant;

#[derive(Serialize)]
struct SearchBody<'a> {
    q: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    filter: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    sort: Vec<String>,
    page: u32,
    #[serde(rename = "hitsPerPage")]
    hits_per_page: u32,
    #[serde(rename = "attributesToRetrieve")]
    attributes_to_retrieve: [String; 1],
}

#[derive(Deserialize)]
struct SearchResponse {
    hits: Vec<Value>,
    #[serde(rename = "totalHits")]
    total_hits: u64,
}

impl SearchEngine for MeilisearchEngine {
    async fn search(
        &self,
        schema: &IndexSchema,
        request: &SearchRequest,
    ) -> Result<SearchHits, SearchError> {
        run(&self.http, &self.uid(schema.index()), schema, request).await
    }
}

async fn run(
    http: &HttpClient,
    uid: &str,
    schema: &IndexSchema,
    request: &SearchRequest,
) -> Result<SearchHits, SearchError> {
    let started = Instant::now();
    request.validate(schema, MAX_LIMIT)?;
    // 只有分页模式返回精确的 `totalHits`；offset 不是 limit 的整数倍时取第一页到窗口末尾再丢弃前 offset 条。
    let (offset, limit) = (request.offset(), request.limit());
    let (page, hits_per_page, skip) = if offset % limit == 0 {
        (offset / limit + 1, limit, 0)
    } else {
        (1, offset + limit, offset as usize)
    };
    let body = SearchBody {
        q: request.query_text(),
        filter: filter::expression(request.all_filters()),
        sort: filter::sorts(request.sorts()),
        page,
        hits_per_page,
        attributes_to_retrieve: [schema.key().to_owned()],
    };
    let path = format!("indexes/{uid}/search");
    let reply = http
        .json::<_, SearchResponse>(Method::POST, &path, Some(&body), "search")
        .await?;
    let response = reply.ok(http, "search")?;
    let key = schema.key();
    let keys: Vec<String> = response
        .hits
        .iter()
        .skip(skip)
        .filter_map(|hit| hit.get(key).and_then(value_key))
        .collect();
    let total = if response.total_hits < u64::from(MAX_WINDOW) {
        Total::Exact(response.total_hits)
    } else {
        Total::AtLeast(response.total_hits)
    };
    Ok(SearchHits {
        keys,
        total,
        took: started.elapsed(),
    })
}
