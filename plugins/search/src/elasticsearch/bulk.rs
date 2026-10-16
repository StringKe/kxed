use super::{missing_index, Cluster};
use crate::http::Reply;
use crate::log_gate::LogGate;
use crate::{IndexOperation, OperationOutcome, SearchError};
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

    /// 探测到从未确认过的索引不存在时逐条 `Failed`，与 trait 默认实现对单条错误的处理一致；超出批次上限整批拒绝。
    /// 索引探测与 bulk 合计以 `timeout` 为界，与同步配置校验的单次写入期限一致。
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

    /// 版本号按 `version_type=external` 写入：集群只接受严格更大的版本，其余返回 409 并计为 `Ignored`。
    /// 删除后的版本墓碑只保留 `index.gc_deletes`（默认 60 秒），更晚到达的旧版本 upsert 不再能被识别。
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
                static DENIED: LogGate = LogGate::new();
                if let Some(suppressed) = DENIED.admit() {
                    tracing::error!(
                        engine = self.http.engine(),
                        suppressed,
                        "search engine denied bulk items, check the engine auth configuration"
                    );
                }
                return Err(SearchError::Unavailable);
            }
            // 索引在 ensure 之后被外部删除：整批不可达，relay 下一轮重新 ensure_index。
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
            // 每一条都是 429 或 5xx 说明集群整体过载或不可用，与文档内容无关，按整批不可达退避、不计 attempts。
            let overloaded = response
                .items
                .iter()
                .flat_map(HashMap::values)
                .filter(|item| matches!(item.status, 429 | 500..=599))
                .count()
                == sent;
            if overloaded {
                static OVERLOADED: LogGate = LogGate::new();
                if let Some(suppressed) = OVERLOADED.admit() {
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

    /// 只保留状态码与错误类型；`reason` 可能带字段值，不向上返回。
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

    /// 读取别名当前指向后用一次 `_aliases` 同时 remove 与 add；读取与切换之间别名若被他人改动，
    /// remove 失败使整次切换回滚。别名名原是具体索引时同一请求用 `remove_index` 删除它并返回该名字。
    pub(crate) async fn swap_alias(
        &self,
        alias: &str,
        new_physical: &str,
    ) -> Result<Option<String>, SearchError> {
        let alias_name = self.physical(alias)?;
        let target = self.physical(new_physical)?;
        self.require(new_physical, &target).await?;
        let path = format!("_alias/{alias_name}");
        let reply = self
            .http
            .json::<Value, HashMap<String, Value>>(Method::GET, &path, None, "get alias")
            .await?;
        let mut current: Vec<String> = match reply {
            Reply::NotFound => Vec::new(),
            other => other.ok(&self.http, "get alias")?.into_keys().collect(),
        };
        current.sort();
        let aliased = !current.is_empty();
        current.retain(|index| *index != target);
        let mut actions: Vec<Value> = current
            .iter()
            .map(|index| json!({"remove": {"index": index, "alias": alias_name}}))
            .collect();
        if !aliased && self.concrete(&alias_name).await? {
            actions.push(json!({"remove_index": {"index": alias_name}}));
            current.push(alias_name.clone());
        }
        actions.push(json!({"add": {"index": target, "alias": alias_name}}));
        let body = json!({ "actions": actions });
        let reply = self
            .http
            .json::<Value, Value>(Method::POST, "_aliases", Some(&body), "swap alias")
            .await?;
        reply.ok(&self.http, "swap alias")?;
        self.remember(&alias_name);
        Ok(current.first().map(|index| self.logical(index)))
    }

    /// 别名指向多个索引时取名字最小的一个，与 `swap_alias` 返回值的取法一致。
    pub(crate) async fn alias_target(&self, alias: &str) -> Result<Option<String>, SearchError> {
        let alias_name = self.physical(alias)?;
        let path = format!("_alias/{alias_name}");
        let reply = self
            .http
            .json::<Value, HashMap<String, Value>>(Method::GET, &path, None, "get alias")
            .await?;
        let mut current: Vec<String> = match reply {
            Reply::NotFound => Vec::new(),
            other => other.ok(&self.http, "get alias")?.into_keys().collect(),
        };
        current.sort();
        if let Some(first) = current.first() {
            return Ok(Some(self.logical(first)));
        }
        let concrete = self.concrete(&alias_name).await?;
        Ok(concrete.then(|| alias.to_owned()))
    }

    /// 名字没有被任何别名占用时，`HEAD` 成功说明它是具体索引。
    async fn concrete(&self, physical: &str) -> Result<bool, SearchError> {
        let reply = self
            .http
            .json::<Value, Value>(Method::HEAD, physical, None, "index exists")
            .await?;
        match reply {
            Reply::NotFound => Ok(false),
            other => other.ok(&self.http, "index exists").map(|_| true),
        }
    }
}

/// 在本地拒绝集群必然拒绝的写入：非对象文档与超出 long 范围的版本号。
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
