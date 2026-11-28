mod io;

use self::io::{append_wal_frame, compact_wal, read_atomic_file, replay_wal, write_atomic_file};
use crate::consensus::error::ConsensusError;
use crate::consensus::log_store::{LogStore, VoteState};
use crate::consensus::types::{LogEntry, LogId, LogIndex, Snapshot, Term};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{Seek, SeekFrom};
use std::path::{Path, PathBuf};

const VOTE_MAGIC: [u8; 4] = *b"KVOT";
const SNAP_MAGIC: [u8; 4] = *b"KSNP";
const DEFAULT_COMPACT_THRESHOLD_BYTES: u64 = 4 * 1024 * 1024;

#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RecordKind {
    AppendBatch = 1,
    TruncateFrom = 2,
    PurgeUpTo = 3,
}

impl RecordKind {
    pub(super) fn from_byte(byte: u8) -> Option<Self> {
        match byte {
            1 => Some(Self::AppendBatch),
            2 => Some(Self::TruncateFrom),
            3 => Some(Self::PurgeUpTo),
            _ => None,
        }
    }
}

#[derive(Serialize, Deserialize)]
pub(super) struct PurgeRecord {
    pub(super) up_to_index: LogIndex,
    pub(super) up_to_term: Term,
}

pub(super) struct WalState {
    pub(super) dir: PathBuf,
    pub(super) wal_path: PathBuf,
    pub(super) wal_file: File,
    pub(super) wal_size: u64,
    pub(super) compact_threshold_bytes: u64,
    pub(super) vote: VoteState,
    pub(super) purged: LogId,
    pub(super) entries: BTreeMap<LogIndex, LogEntry>,
    pub(super) snapshot: Option<Snapshot>,
}

/// 纯 Rust 顺序追加写 WAL 持久化日志存储。
/// `wal.log` 采用 blake3 校验帧支持组提交与半写尾帧截断恢复，`vote.bin` / `snapshot.bin` 通过原子 `rename` 落盘。
pub struct FileWalLogStore {
    state: Mutex<WalState>,
}

impl FileWalLogStore {
    /// 打开或初始化位于 `dir` 的 WAL 存储目录，并自动恢复投票、快照与有效日志。
    pub fn open(dir: impl AsRef<Path>) -> Result<Self, ConsensusError> {
        Self::open_with_compact_threshold(dir, DEFAULT_COMPACT_THRESHOLD_BYTES)
    }

    /// 打开 WAL 存储目录并指定 `purge_up_to` 触发 WAL 重写压缩的字节阈值。
    pub fn open_with_compact_threshold(
        dir: impl AsRef<Path>,
        compact_threshold_bytes: u64,
    ) -> Result<Self, ConsensusError> {
        let dir = dir.as_ref().to_path_buf();
        fs::create_dir_all(&dir).map_err(|err| {
            ConsensusError::storage(format!("create wal dir {}: {err}", dir.display()))
        })?;

        let vote_path = dir.join("vote.bin");
        let snapshot_path = dir.join("snapshot.bin");
        let wal_path = dir.join("wal.log");

        let vote = read_atomic_file::<VoteState>(&vote_path, VOTE_MAGIC)?.unwrap_or_default();
        let snapshot = read_atomic_file::<Snapshot>(&snapshot_path, SNAP_MAGIC)?;
        if let Some(ref snap) = snapshot {
            if !snap.is_valid() {
                return Err(ConsensusError::snapshot("corrupted snapshot file on disk"));
            }
        }

        let mut purged = snapshot
            .as_ref()
            .map(|s| s.meta.log_id())
            .unwrap_or(LogId::ZERO);
        let mut entries = BTreeMap::new();

        let mut wal_file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(&wal_path)
            .map_err(|err| ConsensusError::storage(format!("open wal file: {err}")))?;

        let valid_offset = replay_wal(&mut wal_file, &mut purged, &mut entries)?;
        let file_len = wal_file
            .metadata()
            .map_err(|err| ConsensusError::storage(format!("stat wal file: {err}")))?
            .len();

        if valid_offset < file_len {
            tracing::warn!(
                wal = %wal_path.display(),
                valid_offset,
                file_len,
                "truncated partial or corrupted WAL tail during recovery"
            );
            wal_file
                .set_len(valid_offset)
                .map_err(|err| ConsensusError::storage(format!("truncate wal tail: {err}")))?;
            wal_file
                .sync_data()
                .map_err(|err| ConsensusError::storage(format!("sync truncated wal: {err}")))?;
        }
        wal_file
            .seek(SeekFrom::End(0))
            .map_err(|err| ConsensusError::storage(format!("seek wal end: {err}")))?;

        Ok(Self {
            state: Mutex::new(WalState {
                dir,
                wal_path,
                wal_file,
                wal_size: valid_offset,
                compact_threshold_bytes: compact_threshold_bytes.max(1),
                vote,
                purged,
                entries,
                snapshot,
            }),
        })
    }

    /// 返回当前 WAL 文件路径（供测试与诊断使用）。
    pub fn wal_path(&self) -> PathBuf {
        self.state.lock().wal_path.clone()
    }
}

impl LogStore for FileWalLogStore {
    fn save_vote(&self, vote: VoteState) -> Result<(), ConsensusError> {
        let mut guard = self.state.lock();
        let vote_path = guard.dir.join("vote.bin");
        write_atomic_file(&vote_path, VOTE_MAGIC, &vote)?;
        guard.vote = vote;
        Ok(())
    }

    fn read_vote(&self) -> Result<VoteState, ConsensusError> {
        Ok(self.state.lock().vote)
    }

    fn append_batch(&self, entries: &[LogEntry]) -> Result<(), ConsensusError> {
        if entries.is_empty() {
            return Ok(());
        }
        let mut guard = self.state.lock();
        for entry in entries {
            if entry.index == 0 {
                return Err(ConsensusError::storage("log index must be >= 1"));
            }
            if entry.index <= guard.purged.index {
                return Err(ConsensusError::storage(format!(
                    "cannot append log index {} <= purged index {}",
                    entry.index, guard.purged.index
                )));
            }
        }
        let payload = postcard::to_stdvec(entries)
            .map_err(|err| ConsensusError::codec(format!("encode wal append batch: {err}")))?;
        let written = append_wal_frame(&mut guard.wal_file, RecordKind::AppendBatch, &payload)?;
        guard.wal_size = guard.wal_size.saturating_add(written as u64);
        for entry in entries {
            guard.entries.insert(entry.index, entry.clone());
        }
        Ok(())
    }

    fn read_range(
        &self,
        start: LogIndex,
        end_exclusive: LogIndex,
    ) -> Result<Vec<LogEntry>, ConsensusError> {
        if start >= end_exclusive {
            return Ok(Vec::new());
        }
        let guard = self.state.lock();
        Ok(guard
            .entries
            .range(start..end_exclusive)
            .map(|(_, entry)| entry.clone())
            .collect())
    }

    fn last_log_id(&self) -> Result<LogId, ConsensusError> {
        let guard = self.state.lock();
        if let Some((_, last)) = guard.entries.iter().next_back() {
            return Ok(last.log_id());
        }
        Ok(guard.purged)
    }

    fn first_log_index(&self) -> Result<LogIndex, ConsensusError> {
        let guard = self.state.lock();
        if let Some((first, _)) = guard.entries.iter().next() {
            return Ok(*first);
        }
        Ok(guard.purged.index + 1)
    }

    fn entry_term(&self, index: LogIndex) -> Result<Option<Term>, ConsensusError> {
        if index == 0 {
            return Ok(Some(0));
        }
        let guard = self.state.lock();
        if index == guard.purged.index {
            return Ok(Some(guard.purged.term));
        }
        if index < guard.purged.index {
            return Ok(None);
        }
        Ok(guard.entries.get(&index).map(|entry| entry.term))
    }

    fn truncate_from(&self, from_index: LogIndex) -> Result<(), ConsensusError> {
        let mut guard = self.state.lock();
        let payload = postcard::to_stdvec(&from_index)
            .map_err(|err| ConsensusError::codec(format!("encode wal truncate: {err}")))?;
        let written = append_wal_frame(&mut guard.wal_file, RecordKind::TruncateFrom, &payload)?;
        guard.wal_size = guard.wal_size.saturating_add(written as u64);
        guard.entries.split_off(&from_index);
        Ok(())
    }

    fn purge_up_to(&self, up_to_index: LogIndex, up_to_term: Term) -> Result<(), ConsensusError> {
        let mut guard = self.state.lock();
        let record = PurgeRecord {
            up_to_index,
            up_to_term,
        };
        let payload = postcard::to_stdvec(&record)
            .map_err(|err| ConsensusError::codec(format!("encode wal purge: {err}")))?;
        let written = append_wal_frame(&mut guard.wal_file, RecordKind::PurgeUpTo, &payload)?;
        guard.wal_size = guard.wal_size.saturating_add(written as u64);

        if up_to_index > guard.purged.index {
            guard.purged = LogId::new(up_to_term, up_to_index);
        }
        let keep_from = up_to_index.saturating_add(1);
        guard.entries = guard.entries.split_off(&keep_from);

        if guard.wal_size >= guard.compact_threshold_bytes {
            compact_wal(&mut guard)?;
        }
        Ok(())
    }

    fn save_snapshot(&self, snapshot: &Snapshot) -> Result<(), ConsensusError> {
        if !snapshot.is_valid() {
            return Err(ConsensusError::snapshot(
                "snapshot checksum verification failed",
            ));
        }
        let mut guard = self.state.lock();
        let snap_path = guard.dir.join("snapshot.bin");
        write_atomic_file(&snap_path, SNAP_MAGIC, snapshot)?;
        guard.snapshot = Some(snapshot.clone());
        Ok(())
    }

    fn load_snapshot(&self) -> Result<Option<Snapshot>, ConsensusError> {
        Ok(self.state.lock().snapshot.clone())
    }

    fn flush(&self) -> Result<(), ConsensusError> {
        let guard = self.state.lock();
        guard
            .wal_file
            .sync_data()
            .map_err(|err| ConsensusError::storage(format!("flush wal file: {err}")))
    }
}
