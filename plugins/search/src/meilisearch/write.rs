use super::{missing_index, task, MeilisearchEngine};
use crate::http::{HttpClient, Reply};
use crate::{IndexOp, IndexSchema, IndexWriter, OpOutcome, SearchError, MAX_WINDOW};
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
}

/// 默认 `maxTotalHits` 是 1000，低于 `MAX_WINDOW` 时深分页取不到结果，总数也会被截断。
#[derive(Serialize)]
struct Pagination {
    #[serde(rename = "maxTotalHits")]
    max_total_hits: u32,
}

#[derive(Deserialize)]
struct IndexInfo {
    #[serde(rename = "primaryKey")]
    primary_key: Option<String>,
}

impl IndexWriter for MeilisearchEngine {
    async fn ensure_index(&self, schema: &IndexSchema) -> Result<(), SearchError> {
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
    ) -> Result<OpOutcome, SearchError> {
        let key_field = self.primary_key(index).await?;
        let ops = vec![IndexOp::Upsert {
            key: key.to_owned(),
            version,
            document,
        }];
        let uid = self.uid(index);
        let mut outcomes = write_ops(&self.http, self.task_timeout, &uid, &key_field, ops).await?;
        Ok(outcomes.pop().unwrap_or(OpOutcome::Applied))
    }

    async fn delete(&self, index: &str, key: &str, version: u64) -> Result<OpOutcome, SearchError> {
        let key_field = self.primary_key(index).await?;
        let ops = vec![IndexOp::Delete {
            key: key.to_owned(),
            version,
        }];
        let uid = self.uid(index);
        let mut outcomes = write_ops(&self.http, self.task_timeout, &uid, &key_field, ops).await?;
        Ok(outcomes.pop().unwrap_or(OpOutcome::Applied))
    }

    async fn upsert_batch(
        &self,
        index: &str,
        ops: Vec<IndexOp>,
    ) -> Result<Vec<OpOutcome>, SearchError> {
        let key_field = self.primary_key(index).await?;
        write_ops(
            &self.http,
            self.task_timeout,
            &self.uid(index),
            &key_field,
            ops,
        )
        .await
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
        task::Outcome::Failed(failure) => return Err(SearchError::Engine(failure.message)),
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
    };
    let path = format!("indexes/{uid}/settings");
    let reply = http
        .json::<_, task::TaskHandle>(Method::PATCH, &path, Some(&settings), "ensure_index")
        .await?;
    let handle = reply.ok(http, "ensure_index")?;
    match task::wait(http, handle.task_uid, timeout, "ensure_index").await? {
        task::Outcome::Succeeded => Ok(()),
        task::Outcome::Failed(failure) => Err(SearchError::Engine(failure.message)),
    }
}

/// 一批操作按类型拆成两个 Meilisearch task（新增/更新一个，删除一个），
/// 每个 task 要么整体 succeeded 要么整体 failed，结果按原始下标写回。
async fn write_ops(
    http: &HttpClient,
    timeout: Duration,
    index: &str,
    key_field: &str,
    ops: Vec<IndexOp>,
) -> Result<Vec<OpOutcome>, SearchError> {
    let mut outcomes = vec![OpOutcome::Applied; ops.len()];
    let mut upsert_positions = Vec::new();
    let mut upsert_docs = Vec::new();
    let mut delete_positions = Vec::new();
    let mut delete_ids = Vec::new();
    for (position, op) in ops.into_iter().enumerate() {
        match op {
            IndexOp::Upsert { key, document, .. } => match document {
                Value::Object(mut object) => {
                    // 文档自带同值主键时保留原类型，数值主键才能按数值过滤与排序。
                    let same = object.get(key_field).and_then(super::value_key).as_deref()
                        == Some(key.as_str());
                    if !same {
                        object.insert(key_field.to_owned(), Value::String(key));
                    }
                    upsert_positions.push(position);
                    upsert_docs.push(Value::Object(object));
                }
                _ => {
                    outcomes[position] =
                        OpOutcome::Failed("a document must be a JSON object".to_owned());
                }
            },
            IndexOp::Delete { key, .. } => {
                delete_positions.push(position);
                delete_ids.push(Value::String(key));
            }
        }
    }
    if !upsert_docs.is_empty() {
        let path = format!("indexes/{index}/documents");
        let reply = http
            .json::<_, task::TaskHandle>(Method::POST, &path, Some(&upsert_docs), "upsert_batch")
            .await?;
        let handle = reply.ok(http, "upsert_batch")?;
        apply(
            http,
            timeout,
            handle.task_uid,
            &upsert_positions,
            &mut outcomes,
        )
        .await?;
    }
    if !delete_ids.is_empty() {
        let path = format!("indexes/{index}/documents/delete-batch");
        let reply = http
            .json::<_, task::TaskHandle>(Method::POST, &path, Some(&delete_ids), "upsert_batch")
            .await?;
        let handle = reply.ok(http, "upsert_batch")?;
        apply(
            http,
            timeout,
            handle.task_uid,
            &delete_positions,
            &mut outcomes,
        )
        .await?;
    }
    Ok(outcomes)
}

async fn apply(
    http: &HttpClient,
    timeout: Duration,
    task_uid: u64,
    positions: &[usize],
    outcomes: &mut [OpOutcome],
) -> Result<(), SearchError> {
    if let task::Outcome::Failed(failure) =
        task::wait(http, task_uid, timeout, "upsert_batch").await?
    {
        for &position in positions {
            outcomes[position] = OpOutcome::Failed(failure.message.clone());
        }
    }
    Ok(())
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
        task::Outcome::Failed(failure) => Err(SearchError::Engine(failure.message)),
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
            task::Outcome::Failed(failure) => Err(SearchError::Engine(failure.message)),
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
            task::Outcome::Failed(failure) => return Err(SearchError::Engine(failure.message)),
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
        task::Outcome::Failed(failure) => Err(SearchError::Engine(failure.message)),
    }
}
