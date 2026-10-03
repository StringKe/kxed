use super::TaskStoreError;
use fred::clients::Pool;
use kxed_core::audit::ActorIdKind;
use std::sync::{atomic::AtomicUsize, Arc};
use std::time::Duration;
use tokio::sync::Mutex;

mod audit;
mod claim;
mod config;
mod connection;
mod cron;
mod cron_record;
mod graph;
mod graph_record;
mod record;
mod scripts;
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
    actor_id: ActorIdKind,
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

fn commit(error: TaskStoreError, id: crate::TaskId) -> TaskStoreError {
    match error {
        TaskStoreError::Unavailable => TaskStoreError::CommitUnknown(id),
        other => other,
    }
}

fn retention(duration: Duration) -> Result<String, TaskStoreError> {
    super::cron::retention_millis(duration).map(|millis| millis.to_string())
}
