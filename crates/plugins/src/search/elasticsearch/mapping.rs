use super::{error_type, Cluster, Flavor};
use crate::search::http::Reply;
use crate::search::{IndexSchema, SearchError};
use kxed_core::server_version::Server;
use reqwest::{Method, StatusCode};
use serde_json::{json, Map, Value};

/// Lucene 单个 term 上限 32766 字节，8191 个字符在 UTF-8 下不会超过它。
const KEYWORD_IGNORE_ABOVE: u32 = 8_191;

/// 可搜索字段同时是 text 与 `.keyword` 子字段，过滤、排序与聚合走子字段。
pub(super) fn field_path(schema: &IndexSchema, field: &str) -> String {
    if schema
        .searchable_fields()
        .iter()
        .any(|known| known == field)
    {
        format!("{field}.keyword")
    } else {
        field.to_owned()
    }
}

impl Cluster {
    /// schema 不带字段类型：可搜索字段显式映射为 text，其余字段交给动态映射，数值推断为 long/double，RFC 3339 文本经 date_detection 成为 date，其余文本统一 keyword。
    fn mappings(&self, schema: &IndexSchema) -> Value {
        let mut properties = Map::new();
        for field in schema.searchable_fields() {
            let mut text = json!({
                "type": "text",
                "analyzer": self.options.analyzer,
                "fields": {
                    "keyword": {"type": "keyword", "ignore_above": KEYWORD_IGNORE_ABOVE}
                }
            });
            if let Some(search_analyzer) = &self.options.search_analyzer {
                text["search_analyzer"] = json!(search_analyzer);
            }
            properties.insert(field.clone(), text);
        }
        json!({
            "date_detection": true,
            "dynamic_templates": [{
                "kxed_strings": {
                    "match_mapping_type": "string",
                    "mapping": {"type": "keyword", "ignore_above": KEYWORD_IGNORE_ABOVE}
                }
            }],
            "properties": properties
        })
    }

    /// 幂等：索引不存在时创建；已存在（含并发创建）时追加 mapping，与既有字段类型冲突返回 `Engine`。
    pub(crate) async fn ensure_index(&self, schema: &IndexSchema) -> Result<(), SearchError> {
        let server = match self.flavor {
            Flavor::Elasticsearch => Server::Elasticsearch,
            Flavor::OpenSearch => Server::Opensearch,
        };
        let request = self.http.request(Method::GET, "")?;
        self.http
            .ensure_floor(request, server, &["version", "number"])
            .await?;
        let physical = self.physical(schema.index())?;
        let mappings = self.mappings(schema);
        let exists = self
            .http
            .json::<Value, Value>(Method::HEAD, &physical, None, "index exists")
            .await?;
        match exists {
            Reply::Ok(_) => self.put_mapping(&physical, &mappings).await?,
            Reply::NotFound => self.create(&physical, &mappings).await?,
            other => other.ok(&self.http, "index exists").map(drop)?,
        }
        self.remember(&physical);
        Ok(())
    }

    async fn create(&self, physical: &str, mappings: &Value) -> Result<(), SearchError> {
        let body = json!({ "mappings": mappings });
        let reply = self
            .http
            .json::<Value, Value>(Method::PUT, physical, Some(&body), "create index")
            .await?;
        match reply {
            Reply::Status(StatusCode::BAD_REQUEST, text)
                if error_type(&text).as_deref() == Some("resource_already_exists_exception") =>
            {
                self.put_mapping(physical, mappings).await
            }
            other => other.ok(&self.http, "create index").map(drop),
        }
    }

    async fn put_mapping(&self, physical: &str, mappings: &Value) -> Result<(), SearchError> {
        let path = format!("{physical}/_mapping");
        let reply = self
            .http
            .json::<Value, Value>(Method::PUT, &path, Some(mappings), "put mapping")
            .await?;
        match reply {
            Reply::Status(StatusCode::BAD_REQUEST, _) => Err(SearchError::Engine(format!(
                "{} index {} has a mapping that conflicts with the schema",
                self.http.engine(),
                self.logical(physical)
            ))),
            other => other.ok(&self.http, "put mapping").map(drop),
        }
    }
}
