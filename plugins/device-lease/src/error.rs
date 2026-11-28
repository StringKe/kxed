use kxed_core::{call_failure_error_of, AppErr, CallFailure, FailureClass, StatusCode};
use kxed_plugin_cache::CacheError;

/// 设备操作权租约操作失败的业务结局或底层缓存错误。
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum DeviceLeaseError {
    /// 操作权当前由另一台设备 `holder` 持有。
    #[error("the operation right is held by device {holder}")]
    Taken { holder: String },
    /// 当前设备已失去操作权（过期或被其他设备接管）。
    #[error("this device no longer holds the operation right")]
    Lost,
    /// 接管或竞争期间持有者发生并发变更。
    #[error("another device changed the holder during the takeover; retry")]
    Conflict,
    /// 底层缓存读写失败。
    #[error(transparent)]
    Cache(#[from] CacheError),
}

impl CallFailure for DeviceLeaseError {
    fn code(&self) -> &'static str {
        match self {
            Self::Taken { .. } => "device_lease_taken",
            Self::Lost => "device_lease_lost",
            Self::Conflict => "device_lease_conflict",
            Self::Cache(error) => error.code(),
        }
    }

    fn class(&self) -> FailureClass {
        match self {
            Self::Taken { .. } | Self::Lost | Self::Conflict => FailureClass::Settled,
            Self::Cache(error) => error.class(),
        }
    }
}

impl From<DeviceLeaseError> for AppErr {
    fn from(error: DeviceLeaseError) -> Self {
        match error {
            DeviceLeaseError::Cache(error) => error.into(),
            other => call_failure_error_of(&other, StatusCode::CONFLICT),
        }
    }
}
