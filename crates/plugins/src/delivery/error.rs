use kxed_core::AppErr;
use kxed_core::database::TableNameError;
use std::fmt;

/// 通用交付与吊销控制面错误类型。
#[derive(Debug)]
#[non_exhaustive]
pub enum DeliveryError {
    /// 非法的 `app_id`、`channel`、`pack_id`、平台目标、文件名或路径参数。
    InvalidInput(String),
    /// 发布版本号或 `build` 序号回退（低于已有最新版本），被防回滚护栏拒绝。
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
}

impl fmt::Display for DeliveryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidInput(msg) => write!(f, "invalid delivery input: {msg}"),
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
            Self::Crypto(msg) => write!(f, "delivery cryptographic error: {msg}"),
            Self::NotFound(msg) => write!(f, "delivery resource not found: {msg}"),
            Self::Store(msg) => write!(f, "delivery store error: {msg}"),
        }
    }
}

impl std::error::Error for DeliveryError {}

impl From<DeliveryError> for AppErr {
    fn from(error: DeliveryError) -> Self {
        match error {
            DeliveryError::InvalidInput(msg) => AppErr::bad_request(msg),
            DeliveryError::RollbackRejected { .. }
            | DeliveryError::RevocationSequenceRejected { .. }
            | DeliveryError::AssetConflict { .. } => AppErr::conflict(error.to_string()),
            DeliveryError::NotFound(_) => AppErr::not_found(),
            DeliveryError::Crypto(msg) | DeliveryError::Store(msg) => AppErr::internal(msg),
        }
    }
}

/// [`crate::delivery::DeliveryTables`] 表名配置校验错误。
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum DeliveryTablesError {
    /// 表名或前缀不合法。
    InvalidTableName(TableNameError),
    /// 多张表配置了相同的物理表名。
    DuplicateTableName(String),
}

impl fmt::Display for DeliveryTablesError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidTableName(err) => err.fmt(f),
            Self::DuplicateTableName(name) => {
                write!(f, "duplicate delivery table name configured: {name:?}")
            }
        }
    }
}

impl std::error::Error for DeliveryTablesError {}

impl From<TableNameError> for DeliveryTablesError {
    fn from(err: TableNameError) -> Self {
        Self::InvalidTableName(err)
    }
}
