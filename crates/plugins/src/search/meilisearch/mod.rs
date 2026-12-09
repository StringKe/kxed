//! Meilisearch v1.x 引擎：检索、写入与单字段 facet 分布分析。
//! 写入没有外部版本号（`capabilities().external_versions = false`）：Meilisearch 不支持乐观并发写入，乱序写入的防护完全交给同步层按 key 串行处理，引擎不做读后写探测（见 upsert_batch 的说明）。

#[cfg(feature = "analytics")]
mod analytics;
mod batch;
mod config;
pub(crate) mod filter;
mod search;
pub(crate) mod task;
mod write;

pub use config::MeilisearchConfig;

use crate::search::http::{Auth, HttpClient};
use crate::search::{Engine, EngineCapabilities, SearchError};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{PoisonError, RwLock};
use std::time::Duration;

const MAX_BATCH_DOCS: u32 = 5_000;
const MAX_BATCH_BYTES: u64 = 50 * 1024 * 1024;
/// 默认 `timeout` 与它之和低于默认租约的四分之三，relay 的一次写入能在本轮截止前结束。
const DEFAULT_TASK_TIMEOUT: Duration = Duration::from_secs(10);

pub struct MeilisearchEngine {
    http: HttpClient,
    timeout: Duration,
    task_timeout: Duration,
    index_prefix: String,
    /// index -> primaryKey 字段名，由 `ensure_index` 填充；`upsert`/`upsert_batch` 只拿到裸 index 名（trait 签名如此），要把主键值写回文档就需要这张表记住字段名。
    primary_keys: RwLock<HashMap<String, String>>,
}

impl MeilisearchEngine {
    pub fn new(url: &str, api_key: &str, timeout: Duration) -> Result<Self, SearchError> {
        let http = HttpClient::new(
            "meilisearch",
            url,
            Some(Auth::Bearer(api_key.to_owned())),
            timeout,
        )?;
        Ok(Self {
            http,
            timeout,
            task_timeout: DEFAULT_TASK_TIMEOUT,
            index_prefix: String::new(),
            primary_keys: RwLock::new(HashMap::new()),
        })
    }

    pub fn with_task_timeout(mut self, timeout: Duration) -> Self {
        self.task_timeout = timeout;
        self
    }

    /// 多个应用共用一个实例时区分各自的索引；只允许 ASCII 字母、数字、`-` 与 `_`，至多 64 字节。
    pub fn with_index_prefix(mut self, prefix: impl Into<String>) -> Result<Self, SearchError> {
        self.index_prefix = crate::search::http::index_prefix("meilisearch", prefix.into())?;
        Ok(self)
    }

    fn uid(&self, index: &str) -> String {
        format!("{}{index}", self.index_prefix)
    }

    /// 其他进程建的索引（重建时的物理索引、只跑 relay 的进程）不在本进程缓存里，按需向引擎查一次。
    async fn primary_key(&self, index: &str) -> Result<String, SearchError> {
        let cached = self
            .primary_keys
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(index)
            .cloned();
        if let Some(key) = cached {
            return Ok(key);
        }
        let key = write::primary_key_of(&self.http, &self.uid(index)).await?;
        self.remember_primary_key(index, &key);
        Ok(key)
    }

    fn remember_primary_key(&self, index: &str, key: &str) {
        self.primary_keys
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(index.to_owned(), key.to_owned());
    }

    /// 原地互换 `alias` 与 `new_physical` 两个索引的全部文档与 settings；`alias` 不存在时先建空索引。
    /// 成功后 `alias` 下是新内容，`new_physical` 下变成旧内容，返回 `Some(new_physical)` 供调用方清理。
    pub async fn swap_alias(
        &self,
        alias: &str,
        new_physical: &str,
    ) -> Result<Option<String>, SearchError> {
        let (alias_uid, physical_uid) = (self.uid(alias), self.uid(new_physical));
        write::swap_alias(&self.http, self.task_timeout, &alias_uid, &physical_uid).await?;
        Ok(Some(new_physical.to_owned()))
    }

    /// 删除一个索引；不存在时视为已完成。索引生命周期管理，主要给测试清理和重建物理索引用。
    pub async fn delete_index(&self, index: &str) -> Result<(), SearchError> {
        write::delete_index(&self.http, self.task_timeout, &self.uid(index)).await
    }
}

impl Engine for MeilisearchEngine {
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

fn missing_index(index: &str) -> SearchError {
    SearchError::invalid(format!(
        "index {index} does not exist; call ensure_index first"
    ))
}

/// Meilisearch 返回的主键值折成字符串，与 `SearchHits.keys`、`IndexOperation` 的字符串 key 对齐。
fn value_key(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        Value::Bool(boolean) => Some(boolean.to_string()),
        _ => None,
    }
}
