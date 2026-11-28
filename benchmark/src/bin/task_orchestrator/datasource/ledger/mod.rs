//! 业务外部账本：与 Task 存储同一个数据源，每次 handler 走到副作用就追加一行，不按键去重。
//! 只有框架在接管前撤销了前任 handler，每个 TaskId 才恰好一行；去重会掩盖重叠执行。

mod redis;
mod sql;

use super::events::now_micros;
use kxed::prelude::{Deserialize, Serialize};
use std::sync::OnceLock;
use std::time::Duration;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Row {
    pub task: String,
    pub pid: u32,
    pub attempt: u32,
    pub written_at_micros: u64,
}

pub enum Store {
    Sql(sql::Store),
    Redis(redis::Store),
}

const WRITE_LIMIT: Duration = Duration::from_secs(5);
const WRITE_BACKOFF: Duration = Duration::from_millis(100);

static WRITER: OnceLock<Store> = OnceLock::new();

impl Store {
    async fn open(url: &str, namespace: &str) -> Result<Self, String> {
        if matches!(crate::fixture::backend(url), "redis" | "valkey") {
            redis::Store::open(url, namespace).await.map(Self::Redis)
        } else {
            sql::Store::open(url, namespace).await.map(Self::Sql)
        }
    }

    /// 控制进程在拉起实例前建表；表按 namespace 分行，多次运行共用。
    pub async fn prepare(url: &str, namespace: &str) -> Result<Self, String> {
        let store = Self::open(url, namespace).await?;
        if let Self::Sql(sql) = &store {
            sql.create_table().await?;
        }
        Ok(store)
    }

    async fn append(&self, row: &Row) -> Result<(), String> {
        match self {
            Self::Sql(store) => store.append(row).await,
            Self::Redis(store) => store.append(row).await,
        }
    }

    pub async fn rows(&self) -> Result<Vec<Row>, String> {
        match self {
            Self::Sql(store) => store.rows().await,
            Self::Redis(store) => store.rows().await,
        }
    }

    pub async fn cleanup(&self) -> Result<u64, String> {
        match self {
            Self::Sql(store) => store.cleanup().await,
            Self::Redis(store) => store.cleanup().await,
        }
    }
}

/// 实例启动前连上账本，handler 不在执行中途建连。
pub async fn install(url: &str, namespace: &str) -> Result<(), String> {
    let store = Store::open(url, namespace).await?;
    WRITER
        .set(store)
        .map_err(|_| "ledger writer was installed twice".to_string())
}

/// 业务按常见写法一直重试到写入成功；handler 被框架撤销时这段 future 随之丢弃。
pub async fn append(task: &str, attempt: u32) {
    let store = WRITER
        .get()
        .expect("ledger writer is installed before the App starts");
    let row = Row {
        task: task.to_owned(),
        pid: std::process::id(),
        attempt,
        written_at_micros: now_micros(),
    };
    loop {
        if let Ok(Ok(())) = tokio::time::timeout(WRITE_LIMIT, store.append(&row)).await {
            return;
        }
        tokio::time::sleep(WRITE_BACKOFF).await;
    }
}
