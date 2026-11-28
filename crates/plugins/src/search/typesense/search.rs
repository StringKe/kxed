use super::{filter, TypesenseEngine, ID_FIELD};
use crate::search::{
    IndexSchema, SearchEngine, SearchError, SearchHits, SearchRequest, Total, MAX_LIMIT,
};
use reqwest::Method;
use serde::{Deserialize, Serialize};
use std::time::Instant;

#[derive(Serialize)]
struct SearchParams<'a> {
    q: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    query_by: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    filter_by: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sort_by: Option<String>,
    offset: u32,
    limit: u32,
    include_fields: &'static str,
}

#[derive(Deserialize)]
struct SearchResponse {
    found: u64,
    hits: Vec<Hit>,
}

/// 缺 `id` 的 hit 让整个回包解码失败，与 Elasticsearch 缺 `_id` 一样按引擎错误返回，不静默少一条。
#[derive(Deserialize)]
struct Hit {
    document: Document,
}

#[derive(Deserialize)]
struct Document {
    id: String,
}

impl SearchEngine for TypesenseEngine {
    async fn search(
        &self,
        schema: &IndexSchema,
        request: &SearchRequest,
    ) -> Result<SearchHits, SearchError> {
        let started = Instant::now();
        request.validate(schema, MAX_LIMIT)?;
        let text = request.query_text();
        // `q=*` 不需要 `query_by`；Typesense 也不允许用 `id` 充当检索字段。
        let query_by = schema.searchable_fields().join(",");
        let params = SearchParams {
            q: if text.is_empty() { "*" } else { text },
            query_by: (!query_by.is_empty()).then_some(query_by.as_str()),
            filter_by: filter::expression(request.all_filters())?,
            sort_by: filter::sort_by(request.sorts()),
            offset: request.offset(),
            limit: request.limit(),
            include_fields: ID_FIELD,
        };
        let path = format!("collections/{}/documents/search", self.name(schema.index()));
        let builder = self.request(Method::GET, &path)?.query(&params);
        let reply = self.http.raw::<SearchResponse>(builder, "search").await?;
        let response = reply.ok(&self.http, "search")?;
        let keys = response
            .hits
            .into_iter()
            .map(|hit| hit.document.id)
            .collect();
        Ok(SearchHits {
            keys,
            total: Total::Exact(response.found),
            took: started.elapsed(),
        })
    }
}
