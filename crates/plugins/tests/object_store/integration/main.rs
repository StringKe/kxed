mod config;
mod disk_config;
mod disks;
mod download;
mod handler;
mod lifecycle;
mod local_dir;
mod local_dir_faults;
mod logs;
mod mirror;
mod mirror_config;
mod mirror_retry;
mod multipart_commit;
mod paging;
mod read_budget;
mod topology;
mod transfer;
#[cfg(feature = "object-store-multipart")]
mod upload;
mod variant;
mod write_budget;

use kxed_plugins::object_store::object_store::memory::InMemory;
use kxed_plugins::object_store::object_store::throttle::{ThrottleConfig, ThrottledStore};
use kxed_plugins::object_store::{ObjectStoreClient, ObjectStorePlugin};
use std::sync::Arc;
use std::time::Duration;

pub fn in_memory() -> ObjectStorePlugin {
    ObjectStorePlugin::memory()
}

/// 根目录列举远超 `timeout`：readiness 探测遇到挂起的端点。
pub fn stalled_listing(timeout: Duration) -> ObjectStoreClient {
    throttled(
        ThrottleConfig {
            wait_list_with_delimiter_per_call: Duration::from_secs(30),
            ..ThrottleConfig::default()
        },
        timeout,
    )
}

/// 列举正常、读取远超 `timeout`：启动成功后存储才挂起。
pub fn stalled_reads(timeout: Duration) -> ObjectStoreClient {
    throttled(
        ThrottleConfig {
            wait_get_per_call: Duration::from_secs(30),
            ..ThrottleConfig::default()
        },
        timeout,
    )
}

fn throttled(config: ThrottleConfig, timeout: Duration) -> ObjectStoreClient {
    ObjectStoreClient::new(Arc::new(ThrottledStore::new(InMemory::new(), config)))
        .with_timeout(timeout)
}
