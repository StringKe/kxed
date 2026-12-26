//! 业务库到检索引擎的同步链路：事务内 outbox、租约 relay、全量导入与零停机重建。
//! 机制、状态机与保证见 crate 目录下的 SYNC.md。

mod batch;
mod comments;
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
mod store;
mod tables;
mod unregistered;

pub use config::{
    DEFAULT_BATCH_SIZE, DEFAULT_IMPORT_PAGE_SIZE, MAX_BATCH_SIZE, MAX_IMPORT_PAGE_SIZE, SyncConfig,
    SyncSettings,
};
pub use dead_letter::{DeadLetter, DeadLetterEntry, DeadLetterReplay, MAX_REPLAY_ROWS};
pub use import::{ImportOptions, ImportReport};
pub use outbox::{ClaimedChange, MAX_INDEX_BYTES, MAX_KEY_BYTES};
pub use progress::{ImportProgress, ImportState, SyncFence};
pub use registry::SyncRegistry;
pub use reindex::{ReindexOptions, ReindexReport};
pub use relay::{RelayReport, SyncRelay};
pub use schema::{migrate, migrate_tables};
#[cfg(feature = "seaorm-migration")]
pub use schema::{search_sync_migrations, search_sync_migrations_with_tables};
pub use sql::{
    DEAD_LETTER as DEAD_LETTER_TABLE, OUTBOX as OUTBOX_TABLE, PROGRESS as PROGRESS_TABLE,
};
pub use status::{OutboxBacklog, SyncStatus};
pub use store::{SearchSyncStore, SqlSearchSyncStore, SyncStoreFuture};
pub use tables::{
    DEAD_LETTER_TABLE_SUFFIX, OUTBOX_TABLE_SUFFIX, PROGRESS_TABLE_SUFFIX, SearchSyncTables,
};
#[cfg(test)]
pub(crate) use unregistered::backlogs;
pub(crate) use unregistered::{NamedBacklog, Purged, backlogs_within, purge_within};

use crate::search::SearchError;
use std::future::Future;
use tracing::Instrument;

/// 落库与随后的索引清理跑在独立 task 里：调用方丢弃 future（HTTP 取消、Task drain 到期）时它仍做完。
async fn detached<T: Send + 'static>(
    work: impl Future<Output = T> + Send + 'static,
) -> Result<T, SearchError> {
    match tokio::spawn(work.in_current_span()).await {
        Ok(output) => Ok(output),
        Err(error) if error.is_panic() => std::panic::resume_unwind(error.into_panic()),
        Err(_) => Err(SearchError::Unavailable),
    }
}
