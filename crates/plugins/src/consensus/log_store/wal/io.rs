use super::{PurgeRecord, RecordKind, WalState};
use crate::consensus::error::ConsensusError;
use crate::consensus::types::{LogEntry, LogId, LogIndex};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

const WAL_MAGIC: [u8; 4] = *b"KWAL";
const WAL_VERSION: u8 = 1;
const HEADER_LEN: usize = 4 + 1 + 1 + 4;
const CHECKSUM_LEN: usize = 32;
const MAX_WAL_FRAME_BYTES: usize = 64 * 1024 * 1024;

pub(super) fn encode_wal_frame(
    kind: RecordKind,
    payload: &[u8],
) -> Result<Vec<u8>, ConsensusError> {
    if payload.len() > MAX_WAL_FRAME_BYTES {
        return Err(ConsensusError::storage(format!(
            "wal frame payload {} exceeds max {}",
            payload.len(),
            MAX_WAL_FRAME_BYTES
        )));
    }
    let mut buf = Vec::with_capacity(HEADER_LEN + payload.len() + CHECKSUM_LEN);
    buf.extend_from_slice(&WAL_MAGIC);
    buf.push(WAL_VERSION);
    buf.push(kind as u8);
    buf.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    buf.extend_from_slice(payload);
    let hash = blake3::hash(&buf);
    buf.extend_from_slice(hash.as_bytes());
    Ok(buf)
}

pub(super) fn append_wal_frame(
    file: &mut File,
    kind: RecordKind,
    payload: &[u8],
) -> Result<usize, ConsensusError> {
    let frame = encode_wal_frame(kind, payload)?;
    file.write_all(&frame)
        .map_err(|err| ConsensusError::storage(format!("write wal frame: {err}")))?;
    file.sync_data()
        .map_err(|err| ConsensusError::storage(format!("sync wal frame: {err}")))?;
    Ok(frame.len())
}

pub(super) fn compact_wal(state: &mut WalState) -> Result<(), ConsensusError> {
    let tmp_path = state.dir.join("wal.log.tmp");
    let mut tmp = OpenOptions::new()
        .create(true)
        .truncate(true)
        .read(true)
        .write(true)
        .open(&tmp_path)
        .map_err(|err| ConsensusError::storage(format!("create compacted wal: {err}")))?;

    let mut new_size: u64 = 0;
    if state.purged.index > 0 {
        let purge_payload = postcard::to_stdvec(&PurgeRecord {
            up_to_index: state.purged.index,
            up_to_term: state.purged.term,
        })
        .map_err(|err| ConsensusError::codec(format!("encode compact purge: {err}")))?;
        let frame = encode_wal_frame(RecordKind::PurgeUpTo, &purge_payload)?;
        tmp.write_all(&frame)
            .map_err(|err| ConsensusError::storage(format!("write compacted purge: {err}")))?;
        new_size += frame.len() as u64;
    }

    if !state.entries.is_empty() {
        let remaining: Vec<LogEntry> = state.entries.values().cloned().collect();
        let payload = postcard::to_stdvec(&remaining)
            .map_err(|err| ConsensusError::codec(format!("encode compact entries: {err}")))?;
        let frame = encode_wal_frame(RecordKind::AppendBatch, &payload)?;
        tmp.write_all(&frame)
            .map_err(|err| ConsensusError::storage(format!("write compacted entries: {err}")))?;
        new_size += frame.len() as u64;
    }

    tmp.sync_data()
        .map_err(|err| ConsensusError::storage(format!("sync compacted wal: {err}")))?;
    drop(tmp);

    fs::rename(&tmp_path, &state.wal_path)
        .map_err(|err| ConsensusError::storage(format!("rename compacted wal: {err}")))?;
    sync_dir(&state.dir)?;

    let mut reopened = OpenOptions::new()
        .read(true)
        .write(true)
        .open(&state.wal_path)
        .map_err(|err| ConsensusError::storage(format!("reopen compacted wal: {err}")))?;
    reopened
        .seek(SeekFrom::End(0))
        .map_err(|err| ConsensusError::storage(format!("seek compacted wal: {err}")))?;
    state.wal_file = reopened;
    state.wal_size = new_size;
    Ok(())
}

pub(super) fn replay_wal(
    file: &mut File,
    purged: &mut LogId,
    entries: &mut BTreeMap<LogIndex, LogEntry>,
) -> Result<u64, ConsensusError> {
    file.seek(SeekFrom::Start(0))
        .map_err(|err| ConsensusError::storage(format!("seek wal start: {err}")))?;
    let mut data = Vec::new();
    file.read_to_end(&mut data)
        .map_err(|err| ConsensusError::storage(format!("read wal: {err}")))?;

    let mut offset = 0usize;
    while offset < data.len() {
        if data.len() - offset < HEADER_LEN + CHECKSUM_LEN {
            break;
        }
        let header = &data[offset..offset + HEADER_LEN];
        if header[0..4] != WAL_MAGIC || header[4] != WAL_VERSION {
            break;
        }
        let Some(kind) = RecordKind::from_byte(header[5]) else {
            break;
        };
        let payload_len = u32::from_le_bytes([header[6], header[7], header[8], header[9]]) as usize;
        if payload_len > MAX_WAL_FRAME_BYTES {
            break;
        }
        let frame_len = match HEADER_LEN
            .checked_add(payload_len)
            .and_then(|v| v.checked_add(CHECKSUM_LEN))
        {
            Some(len) => len,
            None => break,
        };
        if data.len() - offset < frame_len {
            break;
        }

        let body_end = offset + HEADER_LEN + payload_len;
        let expected_hash = &data[body_end..body_end + CHECKSUM_LEN];
        let actual_hash = blake3::hash(&data[offset..body_end]);
        if actual_hash.as_bytes() != expected_hash {
            break;
        }

        let payload = &data[offset + HEADER_LEN..body_end];
        match kind {
            RecordKind::AppendBatch => {
                let Ok(batch) = postcard::from_bytes::<Vec<LogEntry>>(payload) else {
                    break;
                };
                for entry in batch {
                    if entry.index > purged.index {
                        entries.insert(entry.index, entry);
                    }
                }
            }
            RecordKind::TruncateFrom => {
                let Ok(from_index) = postcard::from_bytes::<LogIndex>(payload) else {
                    break;
                };
                entries.split_off(&from_index);
            }
            RecordKind::PurgeUpTo => {
                let Ok(rec) = postcard::from_bytes::<PurgeRecord>(payload) else {
                    break;
                };
                if rec.up_to_index > purged.index {
                    *purged = LogId::new(rec.up_to_term, rec.up_to_index);
                }
                let keep_from = rec.up_to_index.saturating_add(1);
                *entries = entries.split_off(&keep_from);
            }
        }
        offset += frame_len;
    }

    Ok(offset as u64)
}

pub(super) fn write_atomic_file<T: Serialize>(
    path: &Path,
    magic: [u8; 4],
    value: &T,
) -> Result<(), ConsensusError> {
    let payload = postcard::to_stdvec(value).map_err(|err| {
        ConsensusError::codec(format!("encode atomic file {}: {err}", path.display()))
    })?;
    let mut buf = Vec::with_capacity(4 + 4 + payload.len() + CHECKSUM_LEN);
    buf.extend_from_slice(&magic);
    buf.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    buf.extend_from_slice(&payload);
    let hash = blake3::hash(&buf);
    buf.extend_from_slice(hash.as_bytes());

    let tmp_path = path.with_extension("tmp");
    let mut file = OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .open(&tmp_path)
        .map_err(|err| {
            ConsensusError::storage(format!("open tmp {}: {err}", tmp_path.display()))
        })?;
    file.write_all(&buf).map_err(|err| {
        ConsensusError::storage(format!("write tmp {}: {err}", tmp_path.display()))
    })?;
    file.sync_data().map_err(|err| {
        ConsensusError::storage(format!("sync tmp {}: {err}", tmp_path.display()))
    })?;
    drop(file);

    fs::rename(&tmp_path, path).map_err(|err| {
        ConsensusError::storage(format!(
            "rename {} -> {}: {err}",
            tmp_path.display(),
            path.display()
        ))
    })?;
    if let Some(parent) = path.parent() {
        sync_dir(parent)?;
    }
    Ok(())
}

pub(super) fn read_atomic_file<T: for<'de> Deserialize<'de>>(
    path: &Path,
    magic: [u8; 4],
) -> Result<Option<T>, ConsensusError> {
    if !path.exists() {
        return Ok(None);
    }
    let data = fs::read(path)
        .map_err(|err| ConsensusError::storage(format!("read {}: {err}", path.display())))?;
    if data.len() < 8 + CHECKSUM_LEN {
        return Err(ConsensusError::storage(format!(
            "corrupted file {}: too short",
            path.display()
        )));
    }
    if data[0..4] != magic {
        return Err(ConsensusError::storage(format!(
            "corrupted file {}: invalid magic",
            path.display()
        )));
    }
    let payload_len = u32::from_le_bytes([data[4], data[5], data[6], data[7]]) as usize;
    let body_end = 8usize
        .checked_add(payload_len)
        .ok_or_else(|| ConsensusError::storage("atomic file length overflow"))?;
    if data.len() != body_end + CHECKSUM_LEN {
        return Err(ConsensusError::storage(format!(
            "corrupted file {}: size mismatch",
            path.display()
        )));
    }
    let actual_hash = blake3::hash(&data[0..body_end]);
    if actual_hash.as_bytes() != &data[body_end..body_end + CHECKSUM_LEN] {
        return Err(ConsensusError::storage(format!(
            "corrupted file {}: checksum mismatch",
            path.display()
        )));
    }
    let value = postcard::from_bytes(&data[8..body_end])
        .map_err(|err| ConsensusError::codec(format!("decode {}: {err}", path.display())))?;
    Ok(Some(value))
}

fn sync_dir(dir: &Path) -> Result<(), ConsensusError> {
    if let Ok(handle) = File::open(dir) {
        let _ = handle.sync_all();
    }
    Ok(())
}
