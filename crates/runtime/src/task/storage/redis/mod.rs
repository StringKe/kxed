use super::TaskStoreError;
use fred::clients::Pool;
use kxed_core::audit::ActorIdKind;
use std::sync::atomic::{AtomicI64, AtomicU64, AtomicUsize};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Mutex;

mod admission;
mod audit;
mod census;
mod claim;
mod config;
mod connection;
mod control;
mod cron;
mod cron_record;
mod dead;
mod followers;
#[cfg(feature = "fuzz")]
pub(crate) mod fuzz;
#[cfg(all(feature = "fuzz", feature = "task-redis"))]
mod fuzz_cron;
mod graph;
mod graph_record;
mod inspection;
mod pending;
mod record;
mod scripts;
mod state;
mod tasks;
mod upkeep;

pub use config::RedisTaskStoreConfig;

#[derive(Clone)]
pub struct RedisTaskStore {
    inner: Arc<Inner>,
}

struct Inner {
    pool: Pool,
    base: String,
    timeout: Duration,
    drivers: Mutex<Vec<tokio::task::JoinHandle<Result<(), fred::error::Error>>>>,
    turn: AtomicUsize,
    /// 每次脚本调用取一个值作 nonce，只需在连接存续期内不重复；随机起点让重启前后的进程不共用序列。
    nonce: AtomicU64,
    actor_id: ActorIdKind,
    /// `TestClock` 前移后只搬移 `due` 的判定；生产恒为 0。
    due_skew_ms: AtomicI64,
}

impl RedisTaskStore {
    fn due_skew(&self) -> i64 {
        self.inner
            .due_skew_ms
            .load(std::sync::atomic::Ordering::Relaxed)
    }
}

impl Drop for Inner {
    fn drop(&mut self) {
        for driver in self.drivers.get_mut() {
            driver.abort();
        }
    }
}

fn lease(lease: super::TaskLease) -> serde_json::Value {
    serde_json::json!({
        "id": lease.id.to_string(), "incarnation": const_hex::encode(lease.incarnation),
        "owner": const_hex::encode(lease.owner), "generation": lease.generation.to_string(),
    })
}

fn commit(error: TaskStoreError, id: crate::task::TaskId) -> TaskStoreError {
    match error {
        TaskStoreError::Unavailable => TaskStoreError::CommitUnknown(id),
        other => other,
    }
}

fn retention(duration: Duration) -> Result<String, TaskStoreError> {
    super::cron::retention_ms(duration).map(|millis| millis.to_string())
}
