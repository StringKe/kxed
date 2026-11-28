//! 导入按主键读业务行生成写入。不按版本拒绝旧写入的引擎上，导入读到的快照可能晚于 relay 写入的新状态落地，导入因此在重试前与写入后按 key 重读业务行。

use super::batch;
use crate::seaorm::sea_orm::sea_query::ColumnType;
use crate::seaorm::sea_orm::{ColumnTrait, DatabaseConnection, QueryFilter};
use crate::search::hydrate::key_value;
use crate::search::{IndexOperation, SearchError, Searchable};
use std::collections::HashMap;

pub(super) struct Rows<M: Searchable> {
    pub column: M::Column,
    pub column_type: ColumnType,
    pub version: u64,
}

impl<M: Searchable> Rows<M> {
    pub(super) fn new(column: M::Column, version: u64) -> Self {
        let column_type = column.def().get_column_type().clone();
        Self {
            column,
            column_type,
            version,
        }
    }

    /// 文档无法序列化时返回它的 key。
    pub(super) fn op(&self, model: &M::Model) -> Result<IndexOperation, String> {
        let (key, version) = (M::key(model), self.version);
        match M::document(model).map(serde_json::to_value) {
            Some(Ok(document)) => Ok(IndexOperation::Upsert {
                key,
                version,
                document,
            }),
            None => Ok(IndexOperation::Delete { key, version }),
            Some(Err(_)) => Err(key),
        }
    }

    /// 按输入顺序返回每个 key 当前的写入：行不存在或主键格式不符时为删除，文档无法序列化时为 `None`。
    pub(super) async fn reload(
        &self,
        db: &DatabaseConnection,
        keys: Vec<String>,
    ) -> Result<Vec<(String, Option<IndexOperation>)>, SearchError> {
        let mut values = Vec::with_capacity(keys.len());
        for key in &keys {
            if let Some(value) = key_value(&self.column_type, key)? {
                values.push(value);
            }
        }
        let mut found = HashMap::with_capacity(values.len());
        if !values.is_empty() {
            let models = M::find()
                .filter(self.column.is_in(values))
                .all(db)
                .await
                .map_err(|error| SearchError::database("search import reload", &error))?;
            for model in &models {
                match self.op(model) {
                    Ok(op) => found.insert(batch::key(&op).to_owned(), Some(op)),
                    Err(key) => found.insert(key, None),
                };
            }
        }
        let version = self.version;
        Ok(keys
            .into_iter()
            .map(|key| {
                let op = found.remove(&key).unwrap_or_else(|| {
                    Some(IndexOperation::Delete {
                        key: key.clone(),
                        version,
                    })
                });
                (key, op)
            })
            .collect())
    }

    /// 写入后业务行已与写入内容不同（含已删除、无法序列化）的 key，作为 outbox 变更交给 relay 在导入之后再写一次。
    pub(super) async fn stale(
        &self,
        db: &DatabaseConnection,
        written: &[IndexOperation],
    ) -> Result<Vec<(String, String)>, SearchError> {
        let keys = written.iter().map(|op| batch::key(op).to_owned()).collect();
        let current = self.reload(db, keys).await?;
        Ok(written
            .iter()
            .zip(current)
            .filter(|(op, (_, now))| now.as_ref() != Some(*op))
            .map(|(_, (key, _))| (M::INDEX.to_owned(), key))
            .collect())
    }
}
