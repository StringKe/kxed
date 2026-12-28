use crate::delivery::{DeliveryError, DeliveryTablesError};
use kxed_core::AppErr;
use kxed_core::database::TableNameError;
use std::fmt;

/// Native Shell 插件错误类型。
#[derive(Debug)]
#[non_exhaustive]
pub enum NshError {
    /// 非法的 `app_id`、`channel`、文件名或路径参数。
    InvalidInput(String),
    /// 发布的 `build` 序号不大于已有最新发布的 `build`，按防回滚规则拒绝。
    RollbackRejected {
        app_id: String,
        channel: String,
        attempted: u64,
        latest: u64,
    },
    /// 吊销列表 `sequence` 必须严格递增，拒绝旧序号重放。
    RevocationSequenceRejected {
        app_id: String,
        attempted: u64,
        latest: u64,
    },
    /// 同一应用、通道与文件名下已存在不同内容的不可变资产，拒绝静默覆盖。
    AssetConflict {
        app_id: String,
        channel: String,
        file_name: String,
        existing_sha256: String,
        attempted_sha256: String,
    },
    /// Ed25519 密钥解析、签名或验签失败。
    Crypto(String),
    /// 目标资源不存在。
    NotFound(String),
    /// 底层存储不可用或执行失败。
    Store(String),
    /// RPC 描述文档解析或代码生成失败。
    RpcCodegen(String),
}

impl From<DeliveryError> for NshError {
    fn from(error: DeliveryError) -> Self {
        match error {
            DeliveryError::InvalidInput(msg) => Self::InvalidInput(msg),
            DeliveryError::RollbackRejected {
                app_id,
                channel,
                attempted,
                latest,
            } => Self::RollbackRejected {
                app_id,
                channel,
                attempted,
                latest,
            },
            DeliveryError::RevocationSequenceRejected {
                app_id,
                attempted,
                latest,
            } => Self::RevocationSequenceRejected {
                app_id,
                attempted,
                latest,
            },
            DeliveryError::AssetConflict {
                app_id,
                channel,
                file_name,
                existing_sha256,
                attempted_sha256,
            } => Self::AssetConflict {
                app_id,
                channel,
                file_name,
                existing_sha256,
                attempted_sha256,
            },
            DeliveryError::Crypto(msg) => Self::Crypto(msg),
            DeliveryError::NotFound(msg) => Self::NotFound(msg),
            DeliveryError::Store(msg) => Self::Store(msg),
        }
    }
}

impl From<NshError> for DeliveryError {
    fn from(error: NshError) -> Self {
        match error {
            NshError::InvalidInput(msg) | NshError::RpcCodegen(msg) => {
                DeliveryError::InvalidInput(msg)
            }
            NshError::RollbackRejected {
                app_id,
                channel,
                attempted,
                latest,
            } => DeliveryError::RollbackRejected {
                app_id,
                channel,
                attempted,
                latest,
            },
            NshError::RevocationSequenceRejected {
                app_id,
                attempted,
                latest,
            } => DeliveryError::RevocationSequenceRejected {
                app_id,
                attempted,
                latest,
            },
            NshError::AssetConflict {
                app_id,
                channel,
                file_name,
                existing_sha256,
                attempted_sha256,
            } => DeliveryError::AssetConflict {
                app_id,
                channel,
                file_name,
                existing_sha256,
                attempted_sha256,
            },
            NshError::Crypto(msg) => DeliveryError::Crypto(msg),
            NshError::NotFound(msg) => DeliveryError::NotFound(msg),
            NshError::Store(msg) => DeliveryError::Store(msg),
        }
    }
}

impl fmt::Display for NshError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidInput(msg) => write!(f, "invalid NSH input: {msg}"),
            Self::RollbackRejected {
                app_id,
                channel,
                attempted,
                latest,
            } => write!(
                f,
                "rollback rejected for {app_id}/{channel}: build {attempted} must be greater than latest build {latest}"
            ),
            Self::RevocationSequenceRejected {
                app_id,
                attempted,
                latest,
            } => write!(
                f,
                "revocation sequence rejected for {app_id}: sequence {attempted} must be greater than latest {latest}"
            ),
            Self::AssetConflict {
                app_id,
                channel,
                file_name,
                existing_sha256,
                attempted_sha256,
            } => write!(
                f,
                "immutable asset conflict for {app_id}/{channel}/{file_name}: existing sha256 {existing_sha256} differs from {attempted_sha256}"
            ),
            Self::Crypto(msg) => write!(f, "NSH cryptographic error: {msg}"),
            Self::NotFound(msg) => write!(f, "NSH resource not found: {msg}"),
            Self::Store(msg) => write!(f, "NSH store error: {msg}"),
            Self::RpcCodegen(msg) => write!(f, "NSH RPC codegen error: {msg}"),
        }
    }
}

impl std::error::Error for NshError {}

impl From<NshError> for AppErr {
    fn from(error: NshError) -> Self {
        match error {
            NshError::InvalidInput(msg) | NshError::RpcCodegen(msg) => AppErr::bad_request(msg),
            NshError::RollbackRejected { .. }
            | NshError::RevocationSequenceRejected { .. }
            | NshError::AssetConflict { .. } => AppErr::conflict(error.to_string()),
            NshError::NotFound(_) => AppErr::not_found(),
            NshError::Crypto(msg) | NshError::Store(msg) => AppErr::internal(msg),
        }
    }
}

/// [`crate::nsh::NshTables`] 表名配置校验错误。
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum NshTablesError {
    /// 表名或前缀不合法。
    InvalidTableName(TableNameError),
    /// 多张表配置了相同的物理表名。
    DuplicateTableName(String),
}

impl From<DeliveryTablesError> for NshTablesError {
    fn from(error: DeliveryTablesError) -> Self {
        match error {
            DeliveryTablesError::InvalidTableName(err) => Self::InvalidTableName(err),
            DeliveryTablesError::DuplicateTableName(name) => Self::DuplicateTableName(name),
        }
    }
}

impl fmt::Display for NshTablesError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidTableName(err) => err.fmt(f),
            Self::DuplicateTableName(name) => {
                write!(f, "duplicate NSH table name configured: {name:?}")
            }
        }
    }
}

impl std::error::Error for NshTablesError {}

impl From<TableNameError> for NshTablesError {
    fn from(err: TableNameError) -> Self {
        Self::InvalidTableName(err)
    }
}
