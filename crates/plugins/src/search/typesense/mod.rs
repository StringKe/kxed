//! Typesense v28+/v29 引擎：检索、同步写入与 facet_by 分组计数/数值 stats 分析。
//! 认证走 `X-TYPESENSE-API-KEY` 头，不经 `HttpClient` 的 `Authorization` 机制；写入没有外部版本号（`capabilities().external_versions = false`），乱序写入的防护交给同步层按 key 串行处理。

mod alias;
#[cfg(feature = "analytics")]
mod analytics;
mod config;
pub(crate) mod filter;
mod search;
pub(crate) mod write;
#[cfg(test)]
mod write_tests;

pub use config::TypesenseConfig;

use crate::search::http::{HttpClient, Reply};
use crate::search::{Engine, EngineCapabilities, SearchError};
use reqwest::{Method, RequestBuilder};
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::time::Duration;

const MAX_BATCH_DOCS: u32 = 5_000;
const MAX_BATCH_BYTES: u64 = 32 * 1024 * 1024;
/// Typesense 文档的保留主键字段名；`IndexSchema::key()` 可能用别的名字，写入时统一映射到这里，这样 `IndexWriter::upsert` 等只拿到裸 index 名的方法也不需要另外记住字段名。
const ID_FIELD: &str = "id";

pub struct TypesenseEngine {
    http: HttpClient,
    api_key: String,
    index_prefix: String,
    locale: String,
    timeout: Duration,
}

impl TypesenseEngine {
    pub fn new(url: &str, api_key: &str, timeout: Duration) -> Result<Self, SearchError> {
        let http = HttpClient::new("typesense", url, None, timeout)?;
        Ok(Self {
            http,
            api_key: api_key.to_owned(),
            index_prefix: String::new(),
            locale: String::new(),
            timeout,
        })
    }

    /// 可搜索文本字段的 Typesense `locale`。默认空值按空白切词，中文需要 `zh` 才能按词匹配；只在建 collection 时生效。
    pub fn with_locale(mut self, locale: impl Into<String>) -> Result<Self, SearchError> {
        let locale = locale.into();
        let valid = locale.len() <= 16
            && locale
                .bytes()
                .all(|byte| byte.is_ascii_alphabetic() || byte == b'-');
        if !valid {
            return Err(SearchError::invalid(
                "typesense locale must be at most 16 bytes of [A-Za-z-]",
            ));
        }
        self.locale = locale;
        Ok(self)
    }

    /// 多个应用共用一个实例时区分各自的 collection 与别名；只允许 ASCII 字母、数字、`-` 与 `_`，至多 64 字节。
    pub fn with_index_prefix(mut self, prefix: impl Into<String>) -> Result<Self, SearchError> {
        self.index_prefix = crate::search::http::index_prefix("typesense", prefix.into())?;
        Ok(self)
    }

    fn name(&self, index: &str) -> String {
        format!("{}{index}", self.index_prefix)
    }

    fn request(&self, method: Method, path: &str) -> Result<RequestBuilder, SearchError> {
        let mut key = reqwest::header::HeaderValue::from_str(&self.api_key)
            .map_err(|_| SearchError::invalid("typesense api key is not valid header text"))?;
        key.set_sensitive(true);
        Ok(self
            .http
            .request(method, path)?
            .header("X-TYPESENSE-API-KEY", key))
    }

    async fn call<B: Serialize + ?Sized, T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        body: Option<&B>,
        operation: &'static str,
    ) -> Result<Reply<T>, SearchError> {
        let mut builder = self.request(method, path)?;
        if let Some(body) = body {
            builder = builder.json(body);
        }
        self.http.raw(builder, operation).await
    }

    /// 把 `alias` 指向 `new_physical`，返回此前别名指向的集合；与别名同名的 collection 在切换时删除并作为返回值，别名与同名 collection 都不存在或别名已指向 `new_physical` 时为 `None`。
    pub async fn swap_alias(
        &self,
        alias: &str,
        new_physical: &str,
    ) -> Result<Option<String>, SearchError> {
        let previous = alias::swap_alias(self, &self.name(alias), &self.name(new_physical)).await?;
        Ok(previous.map(|name| self.logical(name)))
    }

    fn logical(&self, name: String) -> String {
        match name.strip_prefix(&self.index_prefix) {
            Some(logical) => logical.to_owned(),
            None => name,
        }
    }

    /// 删除一个 collection；不存在时视为已完成。索引生命周期管理，主要给测试清理和重建物理索引用。
    pub async fn delete_index(&self, index: &str) -> Result<(), SearchError> {
        write::delete_index(self, &self.name(index)).await
    }
}

impl Engine for TypesenseEngine {
    fn capabilities(&self) -> EngineCapabilities {
        EngineCapabilities {
            relevance: true,
            full_text: true,
            filters: true,
            external_versions: false,
            raw_sql: false,
            max_batch_docs: MAX_BATCH_DOCS,
            max_batch_bytes: MAX_BATCH_BYTES,
        }
    }
}

/// 磁盘或内存越过阈值后写入回 422 并带此原文；资源释放后重试即可成功，按不可达退避而不进 dead letter。
pub(crate) fn out_of_resource(status: reqwest::StatusCode, text: &str) -> bool {
    status == reqwest::StatusCode::UNPROCESSABLE_ENTITY
        && text.contains("running out of resource type")
}

fn missing_index(index: &str) -> SearchError {
    SearchError::invalid(format!(
        "index {index} does not exist; call ensure_index first"
    ))
}
