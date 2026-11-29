use kxed_core::{AppErr, StatusCode};
use std::fmt;

/// 设备解析与规则热更新调用的失败类别。消息不回显更新 URL 或规则文件原文。
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum DeviceError {
    /// 规则快照超出字节上限、JSON 结构不合法、规则总数超限或正则表达式非法。
    InvalidRules(String),
    /// 规则快照文件读取或持久化失败。
    RulesIo(String),
    /// 远程规则快照的 SHA-256 摘要与期望值不一致。
    DigestMismatch,
    /// 远程规则快照下载失败或上游返回非预期状态码。
    UpdateFailed(String),
}

impl DeviceError {
    /// 返回稳定的机器可读错误码。
    pub fn code(&self) -> &'static str {
        match self {
            Self::InvalidRules(_) => "device_invalid_rules",
            Self::RulesIo(_) => "device_rules_failed",
            Self::DigestMismatch => "device_digest_mismatch",
            Self::UpdateFailed(_) => "device_update_failed",
        }
    }
}

impl fmt::Display for DeviceError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidRules(reason) => write!(formatter, "device rules are invalid: {reason}"),
            Self::RulesIo(reason) => {
                write!(formatter, "device rules file operation failed: {reason}")
            }
            Self::DigestMismatch => formatter.write_str("device rules digest mismatch"),
            Self::UpdateFailed(reason) => write!(formatter, "device rules update failed: {reason}"),
        }
    }
}

impl std::error::Error for DeviceError {}

impl From<DeviceError> for AppErr {
    #[track_caller]
    fn from(error: DeviceError) -> Self {
        match error {
            DeviceError::InvalidRules(_) => {
                AppErr::new(StatusCode::UNPROCESSABLE_ENTITY, "device rules are invalid")
                    .with_code(error.code())
            }
            DeviceError::DigestMismatch => {
                AppErr::new(StatusCode::BAD_GATEWAY, "device rules digest mismatch")
                    .with_code(error.code())
            }
            DeviceError::RulesIo(_) | DeviceError::UpdateFailed(_) => {
                AppErr::internal(&error).with_code(error.code())
            }
        }
    }
}
