//! SQL 后端行编解码与方言占位符适配工具（兼容 SQLite / PostgreSQL）。

use kxed_plugin_seaorm::sea_orm::{DbBackend, DbErr, Statement, Value};
use serde::de::DeserializeOwned;
use serde::Serialize;

use crate::core::{PendingState, TransferStatus};

use super::super::error::StoreError;

/// 将 `?` 占位符按方言转换为 PostgreSQL `$1..$N` 或保留 SQLite `?`。
pub(super) fn sql_stmt(
    backend: DbBackend,
    template: &str,
    values: Vec<Value>,
) -> Statement {
    if backend != DbBackend::Postgres {
        return Statement::from_sql_and_values(backend, template, values);
    }
    let mut rendered = String::with_capacity(template.len() + 16);
    let mut idx = 1usize;
    for ch in template.chars() {
        if ch == '?' {
            rendered.push('$');
            rendered.push_str(&idx.to_string());
            idx += 1;
        } else {
            rendered.push(ch);
        }
    }
    Statement::from_sql_and_values(backend, rendered, values)
}

/// 32 位定长小写十六进制，保证 `u128` 零精度损失且字典序与数值序一致。
pub(super) fn encode_u128(value: u128) -> String {
    format!("{value:032x}")
}

pub(super) fn decode_u128(raw: &str) -> Result<u128, StoreError> {
    u128::from_str_radix(raw, 16)
        .map_err(|err| StoreError::Corrupted(format!("invalid u128 hex '{raw}': {err}")))
}

pub(super) fn to_i64(value: u64) -> Result<i64, StoreError> {
    i64::try_from(value)
        .map_err(|_| StoreError::Conflict(format!("u64 value {value} exceeds SQL BIGINT range")))
}

pub(super) fn from_i64(value: i64) -> Result<u64, StoreError> {
    u64::try_from(value)
        .map_err(|_| StoreError::Corrupted(format!("negative SQL BIGINT value {value}")))
}

pub(super) fn encode_postcard<T: Serialize>(value: &T) -> Result<Vec<u8>, StoreError> {
    postcard::to_stdvec(value)
        .map_err(|err| StoreError::Corrupted(format!("postcard encode failed: {err}")))
}

pub(super) fn decode_postcard<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, StoreError> {
    postcard::from_bytes(bytes)
        .map_err(|err| StoreError::Corrupted(format!("postcard decode failed: {err}")))
}

pub(super) fn encode_status(status: TransferStatus) -> Result<(i16, Option<i64>), StoreError> {
    match status {
        TransferStatus::Posted => Ok((0, None)),
        TransferStatus::Pending { expires_at_ms } => {
            Ok((1, expires_at_ms.map(to_i64).transpose()?))
        }
        TransferStatus::PostedFromPending => Ok((2, None)),
        TransferStatus::VoidedPending => Ok((3, None)),
        TransferStatus::Refunded => Ok((4, None)),
        TransferStatus::VoidedOriginal => Ok((5, None)),
        TransferStatus::Tombstone => Ok((6, None)),
    }
}

pub(super) fn decode_status(
    code: i16,
    expires_at_ms: Option<i64>,
) -> Result<TransferStatus, StoreError> {
    match code {
        0 => Ok(TransferStatus::Posted),
        1 => Ok(TransferStatus::Pending {
            expires_at_ms: expires_at_ms.map(from_i64).transpose()?,
        }),
        2 => Ok(TransferStatus::PostedFromPending),
        3 => Ok(TransferStatus::VoidedPending),
        4 => Ok(TransferStatus::Refunded),
        5 => Ok(TransferStatus::VoidedOriginal),
        6 => Ok(TransferStatus::Tombstone),
        _ => Err(StoreError::Corrupted(format!(
            "unknown transfer status code {code}"
        ))),
    }
}

pub(super) fn encode_pending_state(state: PendingState) -> i16 {
    match state {
        PendingState::NotPending => 0,
        PendingState::Open { .. } => 1,
        PendingState::Posted => 2,
        PendingState::Voided => 3,
    }
}

pub(super) fn decode_pending_state(
    code: i16,
    expires_at_ms: Option<i64>,
) -> Result<PendingState, StoreError> {
    match code {
        0 => Ok(PendingState::NotPending),
        1 => Ok(PendingState::Open {
            expires_at_ms: expires_at_ms.map(from_i64).transpose()?,
        }),
        2 => Ok(PendingState::Posted),
        3 => Ok(PendingState::Voided),
        _ => Err(StoreError::Corrupted(format!(
            "unknown pending state code {code}"
        ))),
    }
}

pub(super) fn map_db_err(err: DbErr) -> StoreError {
    tracing::debug!(error = %err, "ledger sql store query failed");
    StoreError::Unavailable(err.to_string())
}
