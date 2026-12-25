use super::client::{Failure, NOT_IMPLEMENTED, Params, UNKNOWN_TABLE, text_cell};
use super::columns::{self, Column, DELETED, KEY, VERSION, column_ddl, parse_type, text_index_ddl};
use super::read_only_settings;
use super::{ClickHouseEngine, missing_index, no_index};
use crate::search::{IndexSchema, SearchError};
use kxed_core::server_version::Server;
use serde_json::Value;
use std::sync::{Arc, PoisonError};

impl ClickHouseEngine {
    /// 只拒绝确认过旧的版本；版本读不到或认不出来时放行，由后面的建表报告原因。
    async fn ensure_floor(&self) -> Result<(), SearchError> {
        let read = read_only_settings("2");
        let text = self
            .send(
                read,
                "SELECT version() FORMAT TSV".to_owned(),
                "server version",
            )
            .await?;
        Server::Clickhouse.ensure(text.trim()).map_err(|message| {
            tracing::error!(%message, "search engine is below the supported floor");
            SearchError::unsupported("the ClickHouse server is older than the supported floor")
        })
    }

    /// 不分区、只按 `_key` 排序：同一 key 的所有版本落在同一排序键下，`FINAL` 才能跨分片去重；租户列不进排序键，否则租户变更会留下旧租户下的一份副本。已有表补齐缺失列，类型不符时拒绝。
    pub(super) async fn create_index(&self, schema: &IndexSchema) -> Result<(), SearchError> {
        self.ensure_floor().await?;
        let declared = columns::declared(schema)?;
        let table = self.table(schema.index())?;
        let mut definitions = vec![
            format!("`{KEY}` String"),
            format!("`{VERSION}` UInt64"),
            format!("`{DELETED}` UInt8"),
        ];
        for column in &declared {
            definitions.push(column_ddl(column)?);
        }
        for column in &declared {
            if let Some(index) = text_index_ddl(schema, column) {
                definitions.push(format!("INDEX {index}"));
            }
        }
        let create = format!(
            "CREATE TABLE IF NOT EXISTS {table} ({}) ENGINE = ReplacingMergeTree(`{VERSION}`, `{DELETED}`) ORDER BY `{KEY}` COMMENT '{}'",
            definitions.join(", "),
            self.physical(schema.index())?
        );
        self.execute(create, "create index").await?;
        let existing = self.load_columns(schema.index()).await?;
        for column in &declared {
            match existing.iter().find(|(name, _)| *name == column.name) {
                Some((_, ty)) if parse_type(ty) == Some(column.kind) => {}
                Some(_) => {
                    return Err(SearchError::invalid(format!(
                        "field {} has another type in the existing ClickHouse table; \
                         build a new index and swap it in",
                        column.name
                    )));
                }
                None => self.add_column(&table, schema, column).await?,
            }
        }
        self.cache(schema.index(), Some(Arc::new(declared)));
        Ok(())
    }

    /// 新列与新索引只作用于之后写入的数据；已有分区片段需要重新同步或 `MATERIALIZE INDEX`。
    async fn add_column(
        &self,
        table: &str,
        schema: &IndexSchema,
        column: &Column,
    ) -> Result<(), SearchError> {
        let add = format!(
            "ALTER TABLE {table} ADD COLUMN IF NOT EXISTS {}",
            column_ddl(column)?
        );
        self.execute(add, "add column").await?;
        if let Some(index) = text_index_ddl(schema, column) {
            let add = format!("ALTER TABLE {table} ADD INDEX IF NOT EXISTS {index}");
            self.execute(add, "add text index").await?;
        }
        Ok(())
    }

    async fn load_columns(&self, index: &str) -> Result<Vec<(String, String)>, SearchError> {
        let mut params = Params::default();
        let database = params.bind("String", &self.database);
        let table = params.bind("String", &self.physical(index)?);
        let sql = format!(
            "SELECT name, type FROM system.columns WHERE database = {database} AND table = {table} ORDER BY position"
        );
        let rows = self.select(index, sql, params, "column lookup").await?;
        Ok(rows
            .rows
            .iter()
            .filter_map(|row| Some((text_cell(row.first()?)?, text_cell(row.get(1)?)?)))
            .collect())
    }

    /// 缓存命中直接返回；未命中时读回表结构，所以别的进程建的表也能写入。
    pub(super) async fn columns_of(&self, index: &str) -> Result<Arc<Vec<Column>>, SearchError> {
        let cached = self
            .columns
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(index)
            .cloned();
        if let Some(columns) = cached {
            return Ok(columns);
        }
        let loaded = self.load_columns(index).await?;
        if loaded.is_empty() {
            return Err(no_index(index));
        }
        let mut columns = Vec::with_capacity(loaded.len());
        for (name, ty) in loaded {
            if matches!(name.as_str(), KEY | VERSION | DELETED) {
                continue;
            }
            let kind = parse_type(&ty).ok_or_else(|| {
                SearchError::Engine(format!("clickhouse column {name} has an unsupported type"))
            })?;
            columns.push(Column { name, kind });
        }
        let columns = Arc::new(columns);
        self.cache(index, Some(columns.clone()));
        Ok(columns)
    }

    pub(super) fn cache(&self, index: &str, columns: Option<Arc<Vec<Column>>>) {
        let mut cache = self.columns.write().unwrap_or_else(PoisonError::into_inner);
        match columns {
            Some(columns) => cache.insert(index.to_owned(), columns),
            None => cache.remove(index),
        };
    }

    async fn comment(&self, index: &str) -> Result<String, SearchError> {
        let mut params = Params::default();
        let database = params.bind("String", &self.database);
        let table = params.bind("String", &self.physical(index)?);
        let sql = format!(
            "SELECT comment FROM system.tables WHERE database = {database} AND name = {table}"
        );
        let rows = self.select(index, sql, params, "table comment").await?;
        Ok(rows
            .rows
            .first()
            .and_then(|row| text_cell(row.first()?))
            .unwrap_or_default())
    }

    pub(super) async fn require_table(&self, index: &str) -> Result<(), SearchError> {
        let sql = format!("EXISTS TABLE {}", self.table(index)?);
        let rows = self.select(index, sql, Params::default(), "flush").await?;
        let exists = rows
            .rows
            .first()
            .and_then(|row| row.first())
            .and_then(Value::as_u64);
        if exists == Some(1) {
            Ok(())
        } else {
            Err(no_index(index))
        }
    }

    /// 使用 `EXCHANGE TABLES` 原子互换表名：互换后 `alias` 提供目标数据，`new_physical` 承载换下的数据并作为 `Some` 返回以供 `drop_index` 回收；`alias` 不存在时直接重命名并返回 `None`。
    /// 要求数据库使用 Atomic 引擎，两个表名均自动附加 `table_prefix`。
    pub(super) async fn exchange(
        &self,
        alias: &str,
        new_physical: &str,
    ) -> Result<Option<String>, SearchError> {
        if alias == new_physical {
            return Err(SearchError::invalid("alias and new index must differ"));
        }
        let alias_table = self.table(alias)?;
        let physical = self.table(new_physical)?;
        // 建表注释记录初始表名并随表互换迁移；别名表已携带目标表注释时说明互换已完成，直接幂等返回。
        if self.comment(alias).await? == self.physical(new_physical)? {
            return Ok(Some(new_physical.to_owned()));
        }
        let exchange = format!("EXCHANGE TABLES {alias_table} AND {physical}");
        let previous = match self.execute(exchange, "swap alias").await {
            Ok(()) => Some(new_physical.to_owned()),
            Err(Failure::Rejected(Some(UNKNOWN_TABLE), _)) => {
                let rename = format!("RENAME TABLE {physical} TO {alias_table}");
                self.execute(rename, "swap alias")
                    .await
                    .map_err(|failure| missing_index(failure, new_physical))?;
                None
            }
            Err(Failure::Rejected(Some(NOT_IMPLEMENTED), _)) => {
                return Err(SearchError::unsupported(
                    "EXCHANGE TABLES needs a database with the Atomic engine",
                ));
            }
            Err(failure) => return Err(failure.into()),
        };
        self.cache(alias, None);
        self.cache(new_physical, None);
        Ok(previous)
    }

    /// 删除一个索引表，用于回收 `swap_alias` 换下的旧数据。
    pub(super) async fn drop_table(&self, index: &str) -> Result<(), SearchError> {
        let drop = format!("DROP TABLE IF EXISTS {}", self.table(index)?);
        self.execute(drop, "drop index").await?;
        self.cache(index, None);
        Ok(())
    }

    /// 同步合并全部分区片段，代价是重写整张表；只供测试或离线维护显式调用，读取正确性不依赖它。
    pub async fn optimize(&self, index: &str) -> Result<(), SearchError> {
        let optimize = format!("OPTIMIZE TABLE {} FINAL", self.table(index)?);
        self.execute(optimize, "optimize")
            .await
            .map_err(|failure| missing_index(failure, index))
    }
}
