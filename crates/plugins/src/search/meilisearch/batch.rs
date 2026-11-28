//! 一个 Meilisearch task 整体 succeeded 或整体 failed。机器与容量类失败按 `Unavailable` 交给调用方整批重试；输入类失败把这一段对半拆开重投，坏文档最终落到单条，其余照常写入。

use super::task;
use crate::search::http::HttpClient;
use crate::search::{IndexOperation, OperationOutcome, SearchError};
use reqwest::Method;
use serde_json::Value;
use std::time::{Duration, Instant};

/// 这些输入错误针对整个索引，与哪条文档无关，拆批只会把同一错误重复 n 次。
const INDEX_LEVEL_CODES: &[&str] = &[
    "index_not_found",
    "index_primary_key_no_candidate_found",
    "index_primary_key_multiple_candidates_found",
];

#[derive(Clone, Copy)]
enum Kind {
    Upsert,
    Delete,
}

impl Kind {
    fn path(self, index: &str) -> String {
        match self {
            Self::Upsert => format!("indexes/{index}/documents"),
            Self::Delete => format!("indexes/{index}/documents/delete-batch"),
        }
    }
}

/// 一批操作按类型拆成新增/更新与删除两类 task，结果按原始下标写回；两类 task 与拆批重投共用一个 `timeout`。
pub(super) async fn write_ops(
    http: &HttpClient,
    timeout: Duration,
    index: &str,
    key_field: &str,
    ops: Vec<IndexOperation>,
) -> Result<Vec<OperationOutcome>, SearchError> {
    let deadline = Instant::now() + timeout;
    let mut outcomes = vec![OperationOutcome::Applied; ops.len()];
    let mut upserts = (Vec::new(), Vec::new());
    let mut deletes = (Vec::new(), Vec::new());
    for (position, op) in ops.into_iter().enumerate() {
        match op {
            IndexOperation::Upsert { key, document, .. } => match document {
                Value::Object(mut object) => {
                    // 文档自带同值主键时保留原类型，数值主键才能按数值过滤与排序。
                    let same = object.get(key_field).and_then(super::value_key).as_deref()
                        == Some(key.as_str());
                    if !same {
                        object.insert(key_field.to_owned(), Value::String(key));
                    }
                    upserts.0.push(position);
                    upserts.1.push(Value::Object(object));
                }
                _ => {
                    outcomes[position] =
                        OperationOutcome::Failed("a document must be a JSON object".to_owned());
                }
            },
            IndexOperation::Delete { key, .. } => {
                deletes.0.push(position);
                deletes.1.push(Value::String(key));
            }
        }
    }
    submit(http, deadline, index, Kind::Upsert, upserts, &mut outcomes).await?;
    submit(http, deadline, index, Kind::Delete, deletes, &mut outcomes).await?;
    Ok(outcomes)
}

async fn submit(
    http: &HttpClient,
    deadline: Instant,
    index: &str,
    kind: Kind,
    batch: (Vec<usize>, Vec<Value>),
    outcomes: &mut [OperationOutcome],
) -> Result<(), SearchError> {
    let mut pending = vec![batch];
    while let Some((positions, items)) = pending.pop() {
        if items.is_empty() {
            continue;
        }
        if Instant::now() >= deadline {
            return Err(SearchError::Unavailable);
        }
        let reply = http
            .json::<_, task::TaskHandle>(
                Method::POST,
                &kind.path(index),
                Some(&items),
                "upsert_batch",
            )
            .await?;
        let handle = reply.ok(http, "upsert_batch")?;
        let task::Outcome::Failed(failure) =
            task::wait_until(http, handle.task_uid, deadline, "upsert_batch").await?
        else {
            continue;
        };
        if failure.transient() {
            return Err(SearchError::Unavailable);
        }
        if positions.len() == 1 || INDEX_LEVEL_CODES.contains(&failure.code.as_str()) {
            for &position in &positions {
                outcomes[position] = OperationOutcome::Failed(failure.reason("upsert_batch"));
            }
            continue;
        }
        let half = positions.len() / 2;
        let (mut left_positions, mut left_items) = (positions, items);
        let right = (left_positions.split_off(half), left_items.split_off(half));
        pending.push(right);
        pending.push((left_positions, left_items));
    }
    Ok(())
}
