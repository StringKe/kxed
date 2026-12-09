use super::batch::write_ops;
use super::{missing_index, task, MeilisearchEngine};
use crate::search::http::{HttpClient, Reply};
use crate::search::{
    IndexOperation, IndexSchema, IndexWriter, OperationOutcome, SearchError, MAX_WINDOW,
};

const MAX_VALUES_PER_FACET: u32 = 100_001;
use kxed_core::server_version::Server;
use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::Duration;

#[derive(Serialize)]
struct CreateIndex<'a> {
    uid: &'a str,
    #[serde(rename = "primaryKey")]
    primary_key: &'a str,
}

#[derive(Serialize)]
struct Settings<'a> {
    #[serde(rename = "searchableAttributes")]
    searchable_attributes: &'a [String],
    #[serde(rename = "filterableAttributes")]
    filterable_attributes: &'a [String],
    #[serde(rename = "sortableAttributes")]
    sortable_attributes: &'a [String],
    pagination: Pagination,
    faceting: Faceting,
}

/// 默认 `maxTotalHits` 是 1000，低于 `MAX_WINDOW` 时深分页取不到结果，总数也会被截断。
#[derive(Serialize)]
struct Pagination {
    #[serde(rename = "maxTotalHits")]
    max_total_hits: u32,
}

/// 默认 `maxValuesPerFacet` 是 100：分组计数要取回全部候选再按查询排序截断，取值集合才与数据库引擎一致。
#[derive(Serialize)]
struct Faceting {
    #[serde(rename = "maxValuesPerFacet")]
    max_values_per_facet: u32,
}

#[derive(Deserialize)]
struct IndexInfo {
    #[serde(rename = "primaryKey")]
    primary_key: Option<String>,
}

impl IndexWriter for MeilisearchEngine {
    async fn ensure_index(&self, schema: &IndexSchema) -> Result<(), SearchError> {
        let request = self.http.request(Method::GET, "version")?;
        self.http
            .ensure_floor(request, Server::Meilisearch, &["pkgVersion"])
            .await?;
        ensure_index(
            &self.http,
            self.task_timeout,
            &self.uid(schema.index()),
            schema,
        )
        .await?;
        self.remember_primary_key(schema.index(), schema.key());
        Ok(())
    }

    async fn upsert(
        &self,
        index: &str,
        key: &str,
        version: u64,
        document: Value,
    ) -> Result<OperationOutcome, SearchError> {
        let ops = vec![IndexOperation::Upsert {
            key: key.to_owned(),
            version,
            document,
        }];
        let mut outcomes = self.upsert_batch(index, ops).await?;
        Ok(outcomes.pop().unwrap_or(OperationOutcome::Applied))
    }

    async fn delete(
        &self,
        index: &str,
        key: &str,
        version: u64,
    ) -> Result<OperationOutcome, SearchError> {
        let ops = vec![IndexOperation::Delete {
            key: key.to_owned(),
            version,
        }];
        let mut outcomes = self.upsert_batch(index, ops).await?;
        Ok(outcomes.pop().unwrap_or(OperationOutcome::Applied))
    }

    /// 整次写入以 `timeout + task_timeout` 为界，与同步配置校验的单次写入期限一致；到期丢弃的 task 在后台取消。
    async fn upsert_batch(
        &self,
        index: &str,
        ops: Vec<IndexOperation>,
    ) -> Result<Vec<OperationOutcome>, SearchError> {
        let write = async {
            let key_field = self.primary_key(index).await?;
            let uid = self.uid(index);
            write_ops(&self.http, self.task_timeout, &uid, &key_field, ops).await
        };
        tokio::time::timeout(self.timeout.saturating_add(self.task_timeout), write)
            .await
            .unwrap_or(Err(SearchError::Unavailable))
    }

    async fn flush(&self, index: &str) -> Result<(), SearchError> {
        let path = format!("indexes/{}", self.uid(index));
        let reply = self
            .http
            .json::<(), IndexInfo>(Method::GET, &path, None, "flush")
            .await?;
        match reply {
            Reply::NotFound => Err(missing_index(index)),
            other => other.ok(&self.http, "flush").map(|_| ()),
        }
    }

    async fn drop_index(&self, index: &str) -> Result<(), SearchError> {
        self.delete_index(index).await
    }

    async fn swap_alias(&self, alias: &str, physical: &str) -> Result<Option<String>, SearchError> {
        MeilisearchEngine::swap_alias(self, alias, physical).await
    }
}

async fn ensure_index(
    http: &HttpClient,
    timeout: Duration,
    uid: &str,
    schema: &IndexSchema,
) -> Result<(), SearchError> {
    let create = CreateIndex {
        uid,
        primary_key: schema.key(),
    };
    let reply = http
        .json::<_, task::TaskHandle>(Method::POST, "indexes", Some(&create), "ensure_index")
        .await?;
    let handle = reply.ok(http, "ensure_index")?;
    match task::wait(http, handle.task_uid, timeout, "ensure_index").await? {
        task::Outcome::Succeeded => {}
        task::Outcome::Failed(failure) if failure.code == "index_already_exists" => {}
        task::Outcome::Failed(failure) => return Err(failure.error("ensure_index")),
    }
    let mut filterable = schema.filterable_fields().to_vec();
    filterable.extend(schema.aggregatable_fields().iter().cloned());
    filterable.sort_unstable();
    filterable.dedup();
    let settings = Settings {
        searchable_attributes: schema.searchable_fields(),
        filterable_attributes: &filterable,
        pagination: Pagination {
            max_total_hits: MAX_WINDOW,
        },
        sortable_attributes: schema.sortable_fields(),
        faceting: Faceting {
            max_values_per_facet: MAX_VALUES_PER_FACET,
        },
    };
    let path = format!("indexes/{uid}/settings");
    let reply = http
        .json::<_, task::TaskHandle>(Method::PATCH, &path, Some(&settings), "ensure_index")
        .await?;
    let handle = reply.ok(http, "ensure_index")?;
    match task::wait(http, handle.task_uid, timeout, "ensure_index").await? {
        task::Outcome::Succeeded => Ok(()),
        task::Outcome::Failed(failure) => Err(failure.error("ensure_index")),
    }
}

pub(super) async fn primary_key_of(http: &HttpClient, index: &str) -> Result<String, SearchError> {
    let reply = http
        .json::<(), IndexInfo>(
            Method::GET,
            &format!("indexes/{index}"),
            None,
            "primary_key",
        )
        .await?;
    let info = match reply {
        Reply::NotFound => return Err(missing_index(index)),
        other => other.ok(http, "primary_key")?,
    };
    info.primary_key.ok_or_else(|| missing_index(index))
}

/// 删除一个索引；索引本不存在时视为已完成，不报错。测试清理与重建物理索引都用它。
pub(super) async fn delete_index(
    http: &HttpClient,
    timeout: Duration,
    index: &str,
) -> Result<(), SearchError> {
    let reply = http
        .json::<(), task::TaskHandle>(
            Method::DELETE,
            &format!("indexes/{index}"),
            None,
            "delete_index",
        )
        .await?;
    let handle = match reply {
        Reply::NotFound => return Ok(()),
        other => other.ok(http, "delete_index")?,
    };
    match task::wait(http, handle.task_uid, timeout, "delete_index").await? {
        task::Outcome::Succeeded => Ok(()),
        task::Outcome::Failed(failure) => Err(failure.error("delete_index")),
    }
}

/// Meilisearch 没有别名，`/swap-indexes` 互换两个索引的内容。`alias` 不存在时先建空索引再互换。
pub(super) async fn swap_alias(
    http: &HttpClient,
    timeout: Duration,
    alias: &str,
    new_physical: &str,
) -> Result<(), SearchError> {
    if let Some(task_uid) = task::find_swap(http, alias, new_physical).await? {
        return match task::wait(http, task_uid, timeout, "swap_alias").await? {
            task::Outcome::Succeeded => Ok(()),
            task::Outcome::Failed(failure) => Err(failure.error("swap_alias")),
        };
    }
    let probe = http
        .json::<(), IndexInfo>(Method::GET, &format!("indexes/{alias}"), None, "swap_alias")
        .await?;
    if matches!(probe, Reply::NotFound) {
        let primary_key = primary_key_of(http, new_physical).await?;
        let create = CreateIndex {
            uid: alias,
            primary_key: &primary_key,
        };
        let reply = http
            .json::<_, task::TaskHandle>(Method::POST, "indexes", Some(&create), "swap_alias")
            .await?;
        let handle = reply.ok(http, "swap_alias")?;
        match task::wait(http, handle.task_uid, timeout, "swap_alias").await? {
            task::Outcome::Succeeded => {}
            task::Outcome::Failed(failure) if failure.code == "index_already_exists" => {}
            task::Outcome::Failed(failure) => return Err(failure.error("swap_alias")),
        }
    } else {
        probe.ok(http, "swap_alias")?;
    }
    let body = serde_json::json!([{ "indexes": [alias, new_physical] }]);
    let reply = http
        .json::<_, task::TaskHandle>(Method::POST, "swap-indexes", Some(&body), "swap_alias")
        .await?;
    let handle = reply.ok(http, "swap_alias")?;
    match task::wait(http, handle.task_uid, timeout, "swap_alias").await? {
        task::Outcome::Succeeded => Ok(()),
        task::Outcome::Failed(failure) => Err(failure.error("swap_alias")),
    }
}
