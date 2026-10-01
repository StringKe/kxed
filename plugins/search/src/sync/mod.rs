//! 业务库到检索引擎的同步链路：事务内 outbox、租约 relay、全量导入与零停机重建。
//! 机制、状态机与保证见 crate 目录下的 SYNC.md。

mod batch;
mod config;
mod dead_letter;
mod handle;
mod import;
mod outbox;
mod progress;
mod registry;
mod reindex;
mod relay;
mod schema;
mod snapshot;
mod sql;
mod status;

pub use config::{
    SyncConfig, SyncSettings, DEFAULT_BATCH_SIZE, DEFAULT_IMPORT_PAGE_SIZE, MAX_BATCH_SIZE,
    MAX_IMPORT_PAGE_SIZE,
};
pub use dead_letter::DeadLetter;
pub use import::{ImportOptions, ImportReport};
pub use outbox::{MAX_INDEX_BYTES, MAX_KEY_BYTES};
pub use progress::{ImportProgress, ImportState};
pub use registry::SyncRegistry;
pub use reindex::{ReindexOptions, ReindexReport};
pub use relay::{RelayReport, SyncRelay};
pub use schema::migrate;
pub use sql::{
    DEAD_LETTER as DEAD_LETTER_TABLE, OUTBOX as OUTBOX_TABLE, PROGRESS as PROGRESS_TABLE,
};
pub use status::SyncStatus;
