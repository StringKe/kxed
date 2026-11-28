use crate::consensus::error::ConsensusError;
use crate::consensus::types::CommittedEntry;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::collections::BTreeMap;

/// 确定性业务状态机抽象，面向批量提交与快照压缩设计。
/// 相同顺序的 `CommittedEntry` 批次必须产生相同状态与响应，且返回响应长度与输入切片相等。
pub trait StateMachine: Send + Sync + 'static {
    type Command: Serialize + DeserializeOwned + Send + Sync + 'static;
    type Response: Serialize + DeserializeOwned + Send + Sync + 'static;
    type Query: Send + Sync + 'static;
    type QueryResponse: Send + Sync + 'static;

    /// 按日志顺序批量应用已提交的命令条目，返回一一对应的执行结果。
    fn apply_batch(&mut self, entries: &[CommittedEntry<Self::Command>]) -> Vec<Self::Response>;

    /// 对当前状态机执行只读查询（由引擎层决定是否经过 ReadIndex 保证线性一致性）。
    fn query(&self, query: &Self::Query) -> Self::QueryResponse;

    /// 将当前完整业务状态序列化为快照字节。
    fn snapshot(&self) -> Vec<u8>;

    /// 从快照字节全量替换当前业务状态。
    fn install_snapshot(&mut self, data: &[u8]) -> Result<(), ConsensusError>;
}

/// 内置键值状态机支持的写命令。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum KvCommand {
    /// 写入或覆盖键值对，返回原值（如有）。
    Put { key: Vec<u8>, value: Vec<u8> },
    /// 删除键，返回原值（如有）。
    Delete { key: Vec<u8> },
    /// 原子比较并交换：当前值等于 `expected` 时替换为 `new_value`（`None` 表示删除）。
    CompareAndSwap {
        key: Vec<u8>,
        expected: Option<Vec<u8>>,
        new_value: Option<Vec<u8>>,
    },
}

/// 内置键值状态机写命令响应。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum KvResponse {
    Previous(Option<Vec<u8>>),
    CasResult {
        swapped: bool,
        current: Option<Vec<u8>>,
    },
}

/// 内置键值状态机只读查询。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KvQuery {
    Get { key: Vec<u8> },
    ScanPrefix { prefix: Vec<u8>, limit: usize },
    Len,
}

/// 内置键值状态机只读查询响应。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KvQueryResponse {
    Value(Option<Vec<u8>>),
    Entries(Vec<(Vec<u8>, Vec<u8>)>),
    Count(usize),
}

/// 开箱即用的有序内存键值状态机，支持 `Put`、`Delete`、`CompareAndSwap` 与线性一致 `Get`。
#[derive(Clone, Debug, Default)]
pub struct KvStateMachine {
    store: BTreeMap<Vec<u8>, Vec<u8>>,
}

impl KvStateMachine {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.store.len()
    }

    pub fn is_empty(&self) -> bool {
        self.store.is_empty()
    }
}

impl StateMachine for KvStateMachine {
    type Command = KvCommand;
    type Response = KvResponse;
    type Query = KvQuery;
    type QueryResponse = KvQueryResponse;

    fn apply_batch(&mut self, entries: &[CommittedEntry<Self::Command>]) -> Vec<Self::Response> {
        let mut responses = Vec::with_capacity(entries.len());
        for entry in entries {
            let response = match &entry.command {
                KvCommand::Put { key, value } => {
                    KvResponse::Previous(self.store.insert(key.clone(), value.clone()))
                }
                KvCommand::Delete { key } => KvResponse::Previous(self.store.remove(key)),
                KvCommand::CompareAndSwap {
                    key,
                    expected,
                    new_value,
                } => {
                    let current = self.store.get(key).cloned();
                    if &current == expected {
                        match new_value {
                            Some(val) => {
                                self.store.insert(key.clone(), val.clone());
                            }
                            None => {
                                self.store.remove(key);
                            }
                        }
                        KvResponse::CasResult {
                            swapped: true,
                            current: new_value.clone(),
                        }
                    } else {
                        KvResponse::CasResult {
                            swapped: false,
                            current,
                        }
                    }
                }
            };
            responses.push(response);
        }
        responses
    }

    fn query(&self, query: &Self::Query) -> Self::QueryResponse {
        match query {
            KvQuery::Get { key } => KvQueryResponse::Value(self.store.get(key).cloned()),
            KvQuery::ScanPrefix { prefix, limit } => {
                let items = self
                    .store
                    .range(prefix.clone()..)
                    .take_while(|(k, _)| k.starts_with(prefix))
                    .take(*limit)
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect();
                KvQueryResponse::Entries(items)
            }
            KvQuery::Len => KvQueryResponse::Count(self.store.len()),
        }
    }

    fn snapshot(&self) -> Vec<u8> {
        postcard::to_stdvec(&self.store).unwrap_or_default()
    }

    fn install_snapshot(&mut self, data: &[u8]) -> Result<(), ConsensusError> {
        if data.is_empty() {
            self.store.clear();
            return Ok(());
        }
        let restored: BTreeMap<Vec<u8>, Vec<u8>> = postcard::from_bytes(data).map_err(|err| {
            ConsensusError::snapshot(format!("decode KvStateMachine snapshot: {err}"))
        })?;
        self.store = restored;
        Ok(())
    }
}
