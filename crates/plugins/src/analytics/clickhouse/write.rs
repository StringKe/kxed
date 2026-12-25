use super::client::{Failure, Params, UNKNOWN_TABLE, text_cell};
use super::columns::{self, KEY, VERSION};
use super::{ClickHouseEngine, no_index};
use crate::search::{IndexOperation, OperationOutcome, SearchError};
use serde_json::Value;
use std::collections::HashMap;

/// 每块 key 作为一个数组参数，分块控制 URL 长度。
const LOOKUP_CHUNK: usize = 1_000;

impl ClickHouseEngine {
    /// 先按主键查出已存最高版本，不高于它的操作记为 `Ignored` 且不写入；其余行合成一条 `INSERT`。
    /// 单条 INSERT 在单个分区内原子提交，所以被接受的操作要么全部 `Applied`，要么整批 `Unavailable`/`Failed`。
    /// 并发写入者之间的预查结果可能过期，最终状态仍由 ReplacingMergeTree 按 `_version` 取最大值决定。
    pub(super) async fn write(
        &self,
        index: &str,
        ops: Vec<IndexOperation>,
    ) -> Result<Vec<OperationOutcome>, SearchError> {
        if ops.len() > self.max_batch_docs as usize {
            return Err(SearchError::invalid(format!(
                "a clickhouse batch takes at most {} operations",
                self.max_batch_docs
            )));
        }
        if ops.is_empty() {
            return Ok(Vec::new());
        }
        let columns = self
            .columns_of(index)
            .await
            .map_err(|error| self.absent(index, error))?;
        let table = self.table(index)?;
        let mut latest = self
            .stored_versions(index, &table, &ops)
            .await
            .map_err(|error| self.absent(index, error))?;
        let mut outcomes = Vec::with_capacity(ops.len());
        let mut accepted = Vec::new();
        let mut body = String::new();
        for (position, op) in ops.iter().enumerate() {
            let (key, version, document) = match op {
                IndexOperation::Upsert {
                    key,
                    version,
                    document,
                } => (key, *version, Some(document)),
                IndexOperation::Delete { key, version } => (key, *version, None),
            };
            if latest.get(key).is_some_and(|stored| *stored >= version) {
                outcomes.push(OperationOutcome::Ignored);
                continue;
            }
            let object = match document {
                Some(Value::Object(object)) => Some(object),
                Some(_) => {
                    outcomes.push(OperationOutcome::Failed(
                        "a document must be a JSON object".into(),
                    ));
                    continue;
                }
                None => None,
            };
            let line = columns::row(&columns, key, version, object).and_then(|row| {
                serde_json::to_string(&row).map_err(|_| "document could not be encoded".to_owned())
            });
            match line {
                Ok(line) => {
                    body.push_str(&line);
                    body.push('\n');
                    latest.insert(key.clone(), version);
                    accepted.push(position);
                    outcomes.push(OperationOutcome::Applied);
                }
                Err(message) => outcomes.push(OperationOutcome::Failed(message)),
            }
        }
        if accepted.is_empty() {
            return Ok(outcomes);
        }
        if body.len() as u64 > self.max_batch_bytes {
            return Err(SearchError::invalid(format!(
                "a clickhouse batch takes at most {} bytes",
                self.max_batch_bytes
            )));
        }
        let mut pairs = vec![(
            "query".to_owned(),
            format!("INSERT INTO {table} FORMAT JSONEachRow"),
        )];
        if self.async_insert {
            pairs.push(("async_insert".into(), "1".into()));
            pairs.push(("wait_for_async_insert".into(), "1".into()));
        }
        // 一条 INSERT 没有逐条结果，可重试的异常码都是节点过载、配额超限、凭据或授权错误、超时、副本不可用或磁盘空间与 IO 失败，按整批不可达退避、不计 attempts。
        let failed = match self.send(pairs, body, "insert").await {
            Ok(_) => return Ok(outcomes),
            Err(Failure::Unreachable | Failure::Retryable) => return Err(SearchError::Unavailable),
            Err(Failure::Rejected(Some(UNKNOWN_TABLE), _)) => {
                return Err(self.absent(index, no_index(index)));
            }
            Err(Failure::Rejected(_, error)) => OperationOutcome::Failed(error.to_string()),
        };
        for position in accepted {
            outcomes[position] = failed.clone();
        }
        Ok(outcomes)
    }

    /// 表在两次写入之间被删除或端点换了实例：清掉列缓存并按不可达返回，relay 重新 ensure 后恢复，不消耗 attempts。
    fn absent(&self, index: &str, error: SearchError) -> SearchError {
        if error != no_index(index) {
            return error;
        }
        self.cache(index, None);
        SearchError::Unavailable
    }

    /// 包含墓碑在内的最高版本；不需要 `FINAL`，`max` 本身就跨所有未合并的行。
    async fn stored_versions(
        &self,
        index: &str,
        table: &str,
        ops: &[IndexOperation],
    ) -> Result<HashMap<String, u64>, SearchError> {
        let mut keys: Vec<&str> = ops
            .iter()
            .map(|op| match op {
                IndexOperation::Upsert { key, .. } | IndexOperation::Delete { key, .. } => {
                    key.as_str()
                }
            })
            .collect();
        keys.sort_unstable();
        keys.dedup();
        let mut stored = HashMap::with_capacity(keys.len());
        for chunk in keys.chunks(LOOKUP_CHUNK) {
            let mut params = Params::default();
            let chunk: Vec<String> = chunk.iter().map(|key| (*key).to_owned()).collect();
            let any: Vec<String> = params
                .arrays("String", &chunk)
                .into_iter()
                .map(|placeholder| format!("`{KEY}` IN {placeholder}"))
                .collect();
            let sql = format!(
                "SELECT `{KEY}`, max(`{VERSION}`) FROM {table} WHERE {} GROUP BY `{KEY}`",
                any.join(" OR ")
            );
            let rows = self.select(index, sql, params, "version lookup").await?;
            for row in rows.rows {
                let key = row.first().and_then(text_cell);
                let version = row.get(1).and_then(Value::as_u64);
                if let (Some(key), Some(version)) = (key, version) {
                    stored.insert(key, version);
                }
            }
        }
        Ok(stored)
    }
}
