//! 单机零外部数据库本地 WAL 存储后端：帧级 `blake3` 校验、`sync_data()` 落盘、尾部半写截断与快照压缩。

mod codec;
mod io;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use parking_lot::Mutex;

use crate::core::{Account, CommittedBatch};

use super::error::StoreError;
use super::types::{
    ColdTransferLookup, CommitReceipt, GroupSnapshot, GroupState, LedgerCommitEvent,
};
use super::{LedgerStore, StoreFuture};

use codec::{
    SnapshotRecord, WalRecord, encode_snapshot_record, encode_wal_record, group_file_stem,
};
use io::{WalInner, append_and_sync, load_directory, write_atomic_file};

/// 基于本地目录 WAL + 原子快照文件的 [`LedgerStore`] 实现。
#[derive(Clone)]
pub struct LocalWalStore {
    dir: PathBuf,
    inner: Arc<Mutex<WalInner>>,
}

impl std::fmt::Debug for LocalWalStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LocalWalStore")
            .field("dir", &self.dir)
            .finish()
    }
}

impl LocalWalStore {
    /// 打开或初始化 WAL 目录，自动加载快照、重放 WAL 并截断尾部半写残帧。
    pub fn open(dir: impl AsRef<Path>) -> Result<Self, StoreError> {
        let dir = dir.as_ref().to_path_buf();
        let inner = load_directory(&dir)?;
        Ok(Self {
            dir,
            inner: Arc::new(Mutex::new(inner)),
        })
    }

    /// 返回指定分片对应的 WAL 文件路径，供运维巡检与故障注入测试使用。
    pub fn wal_path_for_group(&self, group_id: &str) -> PathBuf {
        self.dir.join(format!("{}.wal", group_file_stem(group_id)))
    }

    /// 返回指定分片对应的快照文件路径。
    pub fn snapshot_path_for_group(&self, group_id: &str) -> PathBuf {
        self.dir.join(format!("{}.snap", group_file_stem(group_id)))
    }
}

impl LedgerStore for LocalWalStore {
    fn is_process_local(&self) -> bool {
        true
    }

    fn claim_group<'a>(
        &'a self,
        group_id: &'a str,
        fence: u64,
    ) -> StoreFuture<'a, Result<GroupState, StoreError>> {
        let dir = self.dir.clone();
        let inner = Arc::clone(&self.inner);
        let group_id = group_id.to_owned();
        Box::pin(async move {
            tokio::task::spawn_blocking(move || {
                let mut guard = inner.lock();
                if let Some(existing) = guard.groups.get(&group_id)
                    && existing.claimed
                    && fence < existing.fence
                {
                    return Err(StoreError::FenceStale {
                        expected: existing.fence,
                        actual: fence,
                    });
                }
                let frame = encode_wal_record(&WalRecord::Claim {
                    group_id: group_id.clone(),
                    fence,
                })?;
                append_and_sync(&dir, &mut guard, &group_id, &frame)?;
                let group = guard.groups.entry(group_id.clone()).or_default();
                group.claim(&group_id, fence)
            })
            .await
            .map_err(|err| StoreError::Unavailable(format!("wal task join failed: {err}")))?
        })
    }

    fn commit_batch<'a>(
        &'a self,
        group_id: &'a str,
        fence: u64,
        batch: &'a CommittedBatch,
    ) -> StoreFuture<'a, Result<CommitReceipt, StoreError>> {
        let dir = self.dir.clone();
        let inner = Arc::clone(&self.inner);
        let group_id = group_id.to_owned();
        let batch = batch.clone();
        Box::pin(async move {
            tokio::task::spawn_blocking(move || {
                let mut guard = inner.lock();
                let next_seq = {
                    let group = guard.groups.entry(group_id.clone()).or_default();
                    group.check_active_fence(fence)?;
                    group
                        .commit_seq
                        .checked_add(1)
                        .ok_or_else(|| StoreError::Conflict("commit_seq overflow".to_owned()))?
                };
                let frame = encode_wal_record(&WalRecord::Commit {
                    group_id: group_id.clone(),
                    fence,
                    commit_seq: next_seq,
                    batch: batch.clone(),
                })?;
                append_and_sync(&dir, &mut guard, &group_id, &frame)?;
                let group = guard.groups.entry(group_id.clone()).or_default();
                let (_, committed_transfer_ids) =
                    group.apply_batch(&group_id, fence, next_seq, &batch);
                Ok(CommitReceipt {
                    commit_seq: next_seq,
                    committed_transfer_ids,
                })
            })
            .await
            .map_err(|err| StoreError::Unavailable(format!("wal task join failed: {err}")))?
        })
    }

    fn load_account<'a>(
        &'a self,
        group_id: &'a str,
        account_id: u128,
    ) -> StoreFuture<'a, Result<Option<Account>, StoreError>> {
        Box::pin(async move {
            let guard = self.inner.lock();
            Ok(guard
                .groups
                .get(group_id)
                .and_then(|group| group.accounts.get(&account_id).copied()))
        })
    }

    fn load_transfer<'a>(
        &'a self,
        group_id: &'a str,
        transfer_id: u128,
    ) -> StoreFuture<'a, Result<ColdTransferLookup, StoreError>> {
        Box::pin(async move {
            let guard = self.inner.lock();
            Ok(guard
                .groups
                .get(group_id)
                .map(|group| group.lookup_transfer(transfer_id))
                .unwrap_or_default())
        })
    }

    fn load_events_since<'a>(
        &'a self,
        group_id: &'a str,
        after_seq: u64,
        limit: usize,
    ) -> StoreFuture<'a, Result<Vec<LedgerCommitEvent>, StoreError>> {
        Box::pin(async move {
            let guard = self.inner.lock();
            Ok(guard
                .groups
                .get(group_id)
                .map(|group| group.events_since(after_seq, limit))
                .unwrap_or_default())
        })
    }

    fn save_snapshot<'a>(
        &'a self,
        group_id: &'a str,
        fence: u64,
        snapshot: &'a GroupSnapshot,
    ) -> StoreFuture<'a, Result<(), StoreError>> {
        let dir = self.dir.clone();
        let inner = Arc::clone(&self.inner);
        let group_id = group_id.to_owned();
        let snapshot = snapshot.clone();
        Box::pin(async move {
            tokio::task::spawn_blocking(move || {
                let mut guard = inner.lock();
                let tail_events = {
                    let group = guard.groups.entry(group_id.clone()).or_default();
                    group.check_active_fence(fence)?;
                    group.check_snapshot_seq(snapshot.commit_seq)?;
                    group
                        .events
                        .iter()
                        .filter(|ev| ev.commit_seq > snapshot.commit_seq)
                        .cloned()
                        .collect::<Vec<_>>()
                };

                let snap_bytes = encode_snapshot_record(&SnapshotRecord {
                    group_id: group_id.clone(),
                    fence,
                    snapshot: snapshot.clone(),
                })?;
                let stem = group_file_stem(&group_id);
                write_atomic_file(&dir.join(format!("{stem}.snap")), &snap_bytes)?;

                // 用原子替换重写 WAL，仅保留当前 fence 声明与快照之后的尾部事件以释放旧日志空间。
                let mut compacted = encode_wal_record(&WalRecord::Claim {
                    group_id: group_id.clone(),
                    fence,
                })?;
                for ev in tail_events {
                    let frame = encode_wal_record(&WalRecord::Commit {
                        group_id: group_id.clone(),
                        fence: ev.fence,
                        commit_seq: ev.commit_seq,
                        batch: ev.batch,
                    })?;
                    compacted.extend_from_slice(&frame);
                }
                guard.files.remove(&group_id);
                write_atomic_file(&dir.join(format!("{stem}.wal")), &compacted)?;

                let group = guard.groups.entry(group_id).or_default();
                group.apply_snapshot(snapshot);
                Ok(())
            })
            .await
            .map_err(|err| StoreError::Unavailable(format!("wal task join failed: {err}")))?
        })
    }
}
