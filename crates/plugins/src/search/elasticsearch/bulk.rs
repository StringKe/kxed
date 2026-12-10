use super::{missing_index, Cluster};
use crate::search::http::Reply;
use crate::search::{IndexOperation, OperationOutcome, SearchError};
use kxed_utils::log_gate::LogWindow;
use reqwest::{header, Method};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;

#[derive(Deserialize)]
struct BulkResponse {
    items: Vec<HashMap<String, BulkItem>>,
}

#[derive(Deserialize)]
struct BulkItem {
    status: u16,
    #[serde(default)]
    result: Option<String>,
    #[serde(default)]
    error: Option<ItemError>,
}

#[derive(Deserialize)]
struct ItemError {
    #[serde(rename = "type")]
    kind: String,
}

impl Cluster {
    pub(crate) async fn upsert(
        &self,
        index: &str,
        key: &str,
        version: u64,
        document: Value,
    ) -> Result<OperationOutcome, SearchError> {
        if !document.is_object() {
            return Err(SearchError::invalid("a document must be a JSON object"));
        }
        let op = IndexOperation::Upsert {
            key: key.to_owned(),
            version,
            document,
        };
        self.single(index, op).await
    }

    pub(crate) async fn delete(
        &self,
        index: &str,
        key: &str,
        version: u64,
    ) -> Result<OperationOutcome, SearchError> {
        let op = IndexOperation::Delete {
            key: key.to_owned(),
            version,
        };
        self.single(index, op).await
    }

    async fn single(
        &self,
        index: &str,
        op: IndexOperation,
    ) -> Result<OperationOutcome, SearchError> {
        let physical = self.physical(index)?;
        self.require(index, &physical).await?;
        let mut outcomes = self.bulk(&physical, vec![op]).await?;
        outcomes
            .pop()
            .ok_or_else(|| self.malformed("bulk returned no item"))
    }

    /// 探测到未确认的索引不存在时逐条记为 `Failed`；超出单批文档上限时整批拒绝，总耗时以 `timeout` 为界。
    pub(crate) async fn write_batch(
        &self,
        index: &str,
        ops: Vec<IndexOperation>,
    ) -> Result<Vec<OperationOutcome>, SearchError> {
        if ops.is_empty() {
            return Ok(Vec::new());
        }
        if ops.len() as u64 > u64::from(self.options.max_batch_docs) {
            return Err(SearchError::invalid(format!(
                "a batch takes at most {} operations",
                self.options.max_batch_docs
            )));
        }
        let physical = self.physical(index)?;
        let write = async {
            match self.require(index, &physical).await {
                Ok(()) => self.bulk(&physical, ops).await,
                Err(SearchError::InvalidRequest(message)) => {
                    Ok(vec![OperationOutcome::Failed(message); ops.len()])
                }
                Err(error) => Err(error),
            }
        };
        tokio::time::timeout(self.options.timeout, write)
            .await
            .unwrap_or(Err(SearchError::Unavailable))
    }

    /// 版本号按 `version_type=external` 写入：集群仅接纳严格递增的版本，其余返回 409 并归为 `Ignored`。
    /// 删除版本墓碑保留期受索引 `index.gc_deletes`（默认 60 秒）窗口约束。
    async fn bulk(
        &self,
        physical: &str,
        ops: Vec<IndexOperation>,
    ) -> Result<Vec<OperationOutcome>, SearchError> {
        let mut outcomes: Vec<Option<OperationOutcome>> = Vec::with_capacity(ops.len());
        let mut body = String::new();
        let mut sent = 0_usize;
        for op in &ops {
            match encode(op, &mut body) {
                Ok(()) => {
                    outcomes.push(None);
                    sent += 1;
                }
                Err(message) => outcomes.push(Some(OperationOutcome::Failed(message))),
            }
        }
        if body.len() as u64 > self.options.max_batch_bytes {
            return Err(SearchError::invalid(format!(
                "a batch must not exceed {} bytes",
                self.options.max_batch_bytes
            )));
        }
        if sent > 0 {
            let path = format!("{physical}/_bulk{}", self.options.refresh.query());
            let builder = self
                .http
                .request(Method::POST, &path)?
                .header(header::CONTENT_TYPE, "application/x-ndjson")
                .body(body);
            let reply = self.http.raw::<BulkResponse>(builder, "bulk").await?;
            let response = match reply {
                Reply::NotFound => return Err(missing_index(&self.logical(physical))),
                other => other.ok(&self.http, "bulk")?,
            };
            if response.items.len() != sent {
                return Err(self.malformed("bulk returned a different number of items"));
            }
            let denied = response
                .items
                .iter()
                .flat_map(HashMap::values)
                .any(|item| matches!(item.status, 401 | 403));
            if denied {
                static DENIED: LogWindow = LogWindow::default_window();
                if let Some(suppressed) = DENIED.admit_now() {
                    tracing::error!(
                        engine = self.http.engine(),
                        suppressed,
                        "search engine denied bulk items, check the engine auth configuration"
                    );
                }
                return Err(SearchError::Unavailable);
            }
            let missing = response.items.iter().flat_map(HashMap::values).any(|item| {
                item.status == 404
                    && item
                        .error
                        .as_ref()
                        .is_some_and(|error| error.kind == "index_not_found_exception")
            });
            if missing {
                self.lose(physical);
                return Err(SearchError::Unavailable);
            }
            let overloaded = response
                .items
                .iter()
                .flat_map(HashMap::values)
                .filter(|item| matches!(item.status, 429 | 500..=599))
                .count()
                == sent;
            if overloaded {
                static OVERLOADED: LogWindow = LogWindow::default_window();
                if let Some(suppressed) = OVERLOADED.admit_now() {
                    tracing::warn!(
                        engine = self.http.engine(),
                        items = sent,
                        suppressed,
                        "search engine rejected every bulk item as overloaded"
                    );
                }
                return Err(SearchError::Unavailable);
            }
            let mut items = response.items.into_iter();
            for slot in outcomes.iter_mut().filter(|slot| slot.is_none()) {
                let item = items.next().and_then(|item| item.into_values().next());
                *slot = Some(match item {
                    Some(item) => self.outcome(item),
                    None => OperationOutcome::Failed(format!(
                        "{} bulk item is empty",
                        self.http.engine()
                    )),
                });
            }
        }
        Ok(outcomes.into_iter().flatten().collect())
    }

    fn outcome(&self, item: BulkItem) -> OperationOutcome {
        let kind = item.error.map(|error| error.kind);
        match (item.status, kind.as_deref()) {
            (200 | 201, None) => OperationOutcome::Applied,
            (404, None) if item.result.as_deref() == Some("not_found") => OperationOutcome::Applied,
            (409, Some("version_conflict_engine_exception")) => OperationOutcome::Ignored,
            (429 | 503, _) | (_, Some("es_rejected_execution_exception")) => {
                OperationOutcome::Unavailable
            }
            (500..=599, kind) => OperationOutcome::Retryable(self.item_message(item.status, kind)),
            (status, kind) => OperationOutcome::Failed(self.item_message(status, kind)),
        }
    }

    fn item_message(&self, status: u16, kind: Option<&str>) -> String {
        format!(
            "{} bulk item returned {status} {}",
            self.http.engine(),
            kind.unwrap_or("without error type")
        )
    }

    fn malformed(&self, message: &str) -> SearchError {
        SearchError::Engine(format!("{} {message}", self.http.engine()))
    }

    pub(crate) async fn flush(&self, index: &str) -> Result<(), SearchError> {
        let physical = self.physical(index)?;
        let path = format!("{physical}/_refresh");
        let reply = self
            .http
            .json::<Value, Value>(Method::POST, &path, None, "refresh")
            .await?;
        self.read_reply(reply, index, "refresh").map(drop)
    }
}

/// 在本地拦截非 JSON 对象文档与超出 `i64::MAX` 的外部版本号。
fn encode(op: &IndexOperation, body: &mut String) -> Result<(), String> {
    let (key, version) = match op {
        IndexOperation::Upsert { key, version, .. } | IndexOperation::Delete { key, version } => {
            (key, *version)
        }
    };
    let version = i64::try_from(version)
        .map_err(|_| "version must not exceed i64::MAX for external versioning".to_owned())?;
    let meta = json!({"_id": key, "version": version, "version_type": "external"});
    match op {
        IndexOperation::Upsert { document, .. } => {
            if !document.is_object() {
                return Err("a document must be a JSON object".to_owned());
            }
            body.push_str(&json!({ "index": meta }).to_string());
            body.push('\n');
            body.push_str(&document.to_string());
        }
        IndexOperation::Delete { .. } => body.push_str(&json!({ "delete": meta }).to_string()),
    }
    body.push('\n');
    Ok(())
}
