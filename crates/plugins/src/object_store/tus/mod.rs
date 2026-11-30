//! 标准 TUS 1.0 断点续传协议实现（`creation`、`termination`、`checksum`）。
//! 支持本机目录、S3（>= 5 MiB 分片）与 Cloudflare R2（除末片外严格等长分片），并通过共享会话与持久化尾块支持多实例无状态续传。

mod config;
mod error;
mod hooks;
mod local_staging;
mod multipart_staging;
mod patch;
mod protocol;
mod router;
mod service;
mod session;
mod storage;
mod sweep;
#[cfg(test)]
mod tests;

pub use config::{
    TusConfig, DEFAULT_LOCK_LEASE, DEFAULT_LOCK_WAIT, DEFAULT_MAX_PATCH_BYTES,
    DEFAULT_MAX_SIZE_BYTES, DEFAULT_PART_SIZE_BYTES, DEFAULT_SESSION_LIFETIME,
    DEFAULT_STAGING_PREFIX, MIN_PART_SIZE_BYTES,
};
pub use error::TusError;
pub use hooks::{TusCompletedUpload, TusCreateRequest, TusHooks};
pub use protocol::TUS_VERSION;
pub use service::TusService;
pub use session::{CacheTusSessionStore, TusSession, TusSessionLock, TusSessionStore};
pub use sweep::TusSweepReport;
