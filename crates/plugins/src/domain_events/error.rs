use kxed_core::plugin::PluginError;
use kxed_core::AppErr;
use thiserror::Error;

/// 跨服务领域事件插件错误类型。
#[non_exhaustive]
#[derive(Debug, Error)]
pub enum DomainEventError {
    #[error("failed to serialize domain event `{event_name}`: {message}")]
    Serialize { event_name: String, message: String },
    #[error("failed to deserialize domain event `{event_name}`: {message}")]
    Deserialize { event_name: String, message: String },
    #[error("domain event store error during {operation}: {message}")]
    Store {
        operation: &'static str,
        message: String,
    },
    #[error("domain event transport error: {0}")]
    Transport(String),
    #[error("domain event handler `{consumer_group}` failed: {message}")]
    Handler {
        consumer_group: String,
        message: String,
    },
    #[error("invalid domain event argument: {0}")]
    InvalidArgument(String),
    #[error("domain events plugin is not registered in AppState")]
    NotConfigured,
    #[error("domain event store or runtime is unavailable")]
    Unavailable,
}

impl DomainEventError {
    pub(crate) fn store(operation: &'static str, err: impl std::fmt::Display) -> Self {
        Self::Store {
            operation,
            message: err.to_string(),
        }
    }

    pub(crate) fn serialize(event_name: impl Into<String>, err: impl std::fmt::Display) -> Self {
        Self::Serialize {
            event_name: event_name.into(),
            message: err.to_string(),
        }
    }

    pub(crate) fn deserialize(event_name: impl Into<String>, err: impl std::fmt::Display) -> Self {
        Self::Deserialize {
            event_name: event_name.into(),
            message: err.to_string(),
        }
    }
}

impl From<DomainEventError> for AppErr {
    fn from(err: DomainEventError) -> Self {
        match err {
            DomainEventError::InvalidArgument(msg) => AppErr::bad_request(msg),
            DomainEventError::Unavailable | DomainEventError::NotConfigured => {
                AppErr::new(kxed_core::StatusCode::SERVICE_UNAVAILABLE, err.to_string())
            }
            other => AppErr::internal(other.to_string()),
        }
    }
}

impl From<DomainEventError> for PluginError {
    fn from(err: DomainEventError) -> Self {
        PluginError::message(err.to_string())
    }
}
