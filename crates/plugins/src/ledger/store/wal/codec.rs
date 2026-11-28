//! 本地 WAL 与快照帧编解码：定长帧头 + `postcard` 载荷 + `blake3` 32 字节校验和。

use serde::{Deserialize, Serialize};

use crate::ledger::core::CommittedBatch;

use super::super::error::StoreError;
use super::super::types::GroupSnapshot;

pub(super) const WAL_MAGIC: [u8; 4] = *b"KXLW";
pub(super) const SNAP_MAGIC: [u8; 4] = *b"KXLS";
pub(super) const FORMAT_VERSION: u16 = 1;
pub(super) const HEADER_LEN: usize = 12;
pub(super) const CHECKSUM_LEN: usize = 32;

pub(super) const KIND_CLAIM: u16 = 1;
pub(super) const KIND_COMMIT: u16 = 2;
pub(super) const KIND_SNAPSHOT: u16 = 3;

/// WAL 持久化记录类型。
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(super) enum WalRecord {
    Claim {
        group_id: String,
        fence: u64,
    },
    Commit {
        group_id: String,
        fence: u64,
        commit_seq: u64,
        batch: CommittedBatch,
    },
}

/// 原子快照文件载荷，携带最新 `fence` 以便截断 WAL 后仍保留防脑裂屏障。
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(super) struct SnapshotRecord {
    pub(super) group_id: String,
    pub(super) fence: u64,
    pub(super) snapshot: GroupSnapshot,
}

/// 将任意 `group_id` 映射为无路径穿越风险的定长文件名前缀。
pub(super) fn group_file_stem(group_id: &str) -> String {
    let hash = blake3::hash(group_id.as_bytes()).to_hex();
    format!("group_{}", &hash[..32])
}

pub(super) fn encode_wal_record(record: &WalRecord) -> Result<Vec<u8>, StoreError> {
    let kind = match record {
        WalRecord::Claim { .. } => KIND_CLAIM,
        WalRecord::Commit { .. } => KIND_COMMIT,
    };
    let payload = postcard::to_stdvec(record)
        .map_err(|err| StoreError::Corrupted(format!("encode wal record failed: {err}")))?;
    encode_frame(WAL_MAGIC, kind, &payload)
}

pub(super) fn encode_snapshot_record(record: &SnapshotRecord) -> Result<Vec<u8>, StoreError> {
    let payload = postcard::to_stdvec(record)
        .map_err(|err| StoreError::Corrupted(format!("encode snapshot failed: {err}")))?;
    encode_frame(SNAP_MAGIC, KIND_SNAPSHOT, &payload)
}

pub(super) fn decode_snapshot_record(bytes: &[u8]) -> Result<SnapshotRecord, StoreError> {
    if bytes.len() < HEADER_LEN + CHECKSUM_LEN {
        return Err(StoreError::Corrupted(
            "snapshot file truncated below minimum frame size".to_owned(),
        ));
    }
    let magic: [u8; 4] = bytes[0..4].try_into().unwrap_or_default();
    let version = u16::from_le_bytes([bytes[4], bytes[5]]);
    let kind = u16::from_le_bytes([bytes[6], bytes[7]]);
    let payload_len = u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]) as usize;
    if magic != SNAP_MAGIC || version != FORMAT_VERSION || kind != KIND_SNAPSHOT {
        return Err(StoreError::Corrupted("invalid snapshot header".to_owned()));
    }
    let expected_len = HEADER_LEN
        .checked_add(payload_len)
        .and_then(|v| v.checked_add(CHECKSUM_LEN))
        .ok_or_else(|| StoreError::Corrupted("snapshot frame length overflow".to_owned()))?;
    if bytes.len() != expected_len {
        return Err(StoreError::Corrupted(
            "snapshot file length mismatch".to_owned(),
        ));
    }
    let body_end = HEADER_LEN + payload_len;
    let computed = blake3::hash(&bytes[..body_end]);
    if computed.as_bytes() != &bytes[body_end..expected_len] {
        return Err(StoreError::Corrupted(
            "snapshot checksum mismatch".to_owned(),
        ));
    }
    postcard::from_bytes(&bytes[HEADER_LEN..body_end])
        .map_err(|err| StoreError::Corrupted(format!("decode snapshot payload failed: {err}")))
}

/// 顺序解码 WAL 帧，容忍尾部半写截断（torn write），拒绝中间帧损坏。
pub(super) fn decode_wal_frames(bytes: &[u8]) -> Result<(Vec<WalRecord>, usize, bool), StoreError> {
    let mut records = Vec::new();
    let mut pos = 0usize;
    let mut truncated_tail = false;

    while pos < bytes.len() {
        let remaining = bytes.len() - pos;
        if remaining < HEADER_LEN {
            truncated_tail = true;
            break;
        }
        let magic = &bytes[pos..pos + 4];
        let version = u16::from_le_bytes([bytes[pos + 4], bytes[pos + 5]]);
        let kind = u16::from_le_bytes([bytes[pos + 6], bytes[pos + 7]]);
        let payload_len = u32::from_le_bytes([
            bytes[pos + 8],
            bytes[pos + 9],
            bytes[pos + 10],
            bytes[pos + 11],
        ]) as usize;

        if magic != WAL_MAGIC || version != FORMAT_VERSION {
            if remaining < HEADER_LEN + CHECKSUM_LEN {
                truncated_tail = true;
                break;
            }
            return Err(StoreError::Corrupted(format!(
                "invalid wal frame header at offset {pos}"
            )));
        }
        if kind != KIND_CLAIM && kind != KIND_COMMIT {
            return Err(StoreError::Corrupted(format!(
                "unknown wal frame kind {kind} at offset {pos}"
            )));
        }

        let Some(frame_len) = HEADER_LEN
            .checked_add(payload_len)
            .and_then(|v| v.checked_add(CHECKSUM_LEN))
        else {
            return Err(StoreError::Corrupted(format!(
                "wal frame length overflow at offset {pos}"
            )));
        };

        if frame_len > remaining {
            truncated_tail = true;
            break;
        }

        let body_end = pos + HEADER_LEN + payload_len;
        let frame_end = pos + frame_len;
        let computed = blake3::hash(&bytes[pos..body_end]);
        if computed.as_bytes() != &bytes[body_end..frame_end] {
            if frame_end == bytes.len() {
                truncated_tail = true;
                break;
            }
            return Err(StoreError::Corrupted(format!(
                "wal frame checksum mismatch at offset {pos}"
            )));
        }

        let record: WalRecord =
            postcard::from_bytes(&bytes[pos + HEADER_LEN..body_end]).map_err(|err| {
                StoreError::Corrupted(format!("decode wal payload at offset {pos} failed: {err}"))
            })?;
        records.push(record);
        pos = frame_end;
    }

    Ok((records, pos, truncated_tail))
}

fn encode_frame(magic: [u8; 4], kind: u16, payload: &[u8]) -> Result<Vec<u8>, StoreError> {
    let payload_len = u32::try_from(payload.len())
        .map_err(|_| StoreError::Conflict("wal frame payload exceeds u32::MAX".to_owned()))?;
    let mut buf = Vec::with_capacity(HEADER_LEN + payload.len() + CHECKSUM_LEN);
    buf.extend_from_slice(&magic);
    buf.extend_from_slice(&FORMAT_VERSION.to_le_bytes());
    buf.extend_from_slice(&kind.to_le_bytes());
    buf.extend_from_slice(&payload_len.to_le_bytes());
    buf.extend_from_slice(payload);
    let hash = blake3::hash(&buf);
    buf.extend_from_slice(hash.as_bytes());
    Ok(buf)
}
