//! 本地 WAL 文件加载、重放、原子快照落盘与尾部半写截断辅助。

use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::Path;

use super::super::error::StoreError;
use super::super::state::GroupProjection;
use super::codec::{decode_snapshot_record, decode_wal_frames, group_file_stem, WalRecord};

#[derive(Default)]
pub(super) struct WalInner {
    pub(super) groups: HashMap<String, GroupProjection>,
    pub(super) files: HashMap<String, File>,
}

/// 扫描目录中的 `.snap` 与 `.wal`，先加载快照再重放日志，自动截断尾部半写帧。
pub(super) fn load_directory(dir: &Path) -> Result<WalInner, StoreError> {
    fs::create_dir_all(dir).map_err(io_err)?;
    let mut inner = WalInner::default();
    let mut snap_paths = Vec::new();
    let mut wal_paths = Vec::new();

    for entry in fs::read_dir(dir).map_err(io_err)? {
        let entry = entry.map_err(io_err)?;
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if name.ends_with(".tmp") {
            let _ = fs::remove_file(&path);
        } else if name.ends_with(".snap") {
            snap_paths.push(path);
        } else if name.ends_with(".wal") {
            wal_paths.push(path);
        }
    }

    snap_paths.sort();
    wal_paths.sort();

    for path in snap_paths {
        let bytes = fs::read(&path).map_err(io_err)?;
        let snap = decode_snapshot_record(&bytes)?;
        let group = inner.groups.entry(snap.group_id.clone()).or_default();
        group.claimed = true;
        group.fence = group.fence.max(snap.fence);
        group.apply_snapshot(snap.snapshot);
    }

    for path in wal_paths {
        let bytes = fs::read(&path).map_err(io_err)?;
        let (records, valid_offset, truncated_tail) = decode_wal_frames(&bytes)?;
        if truncated_tail {
            tracing::warn!(
                path = %path.display(),
                original_len = bytes.len(),
                valid_offset,
                "truncated torn tail frame in ledger wal"
            );
            let file = OpenOptions::new().write(true).open(&path).map_err(io_err)?;
            file.set_len(valid_offset as u64).map_err(io_err)?;
            file.sync_data().map_err(io_err)?;
        }
        for record in records {
            replay_record(&mut inner.groups, record);
        }
    }

    Ok(inner)
}

pub(super) fn append_and_sync(
    dir: &Path,
    inner: &mut WalInner,
    group_id: &str,
    frame: &[u8],
) -> Result<(), StoreError> {
    let path = dir.join(format!("{}.wal", group_file_stem(group_id)));
    let file = match inner.files.entry(group_id.to_owned()) {
        std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
        std::collections::hash_map::Entry::Vacant(entry) => {
            let opened = OpenOptions::new()
                .create(true)
                .append(true)
                .open(&path)
                .map_err(io_err)?;
            entry.insert(opened)
        }
    };
    file.write_all(frame).map_err(io_err)?;
    file.sync_data().map_err(io_err)?;
    Ok(())
}

pub(super) fn write_atomic_file(target: &Path, bytes: &[u8]) -> Result<(), StoreError> {
    let tmp = target.with_extension(format!(
        "{}.tmp",
        target
            .extension()
            .and_then(|ext| ext.to_str())
            .unwrap_or("bin")
    ));
    let mut file = OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .open(&tmp)
        .map_err(io_err)?;
    file.write_all(bytes).map_err(io_err)?;
    file.sync_all().map_err(io_err)?;
    drop(file);
    fs::rename(&tmp, target).map_err(io_err)?;
    Ok(())
}

fn replay_record(groups: &mut HashMap<String, GroupProjection>, record: WalRecord) {
    match record {
        WalRecord::Claim { group_id, fence } => {
            let group = groups.entry(group_id).or_default();
            group.claimed = true;
            if fence > group.fence {
                group.fence = fence;
            }
        }
        WalRecord::Commit {
            group_id,
            fence,
            commit_seq,
            batch,
        } => {
            let group = groups.entry(group_id.clone()).or_default();
            let snap_seq = group.snapshot.as_ref().map_or(0, |snap| snap.commit_seq);
            if commit_seq <= snap_seq {
                group.claimed = true;
                group.fence = group.fence.max(fence);
                group.commit_seq = group.commit_seq.max(commit_seq);
                return;
            }
            group.apply_batch(&group_id, fence, commit_seq, &batch);
        }
    }
}

fn io_err(err: std::io::Error) -> StoreError {
    StoreError::Io(err.to_string())
}
