use kxed_core::plugin::PluginError;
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
    #[error("domain event consumer group `{consumer_group}` not found for event `{event_name}`")]
    ConsumerGroupNotFound {
        event_name: String,
        consumer_group: String,
    },
    #[error("invalid domain event argument: {0}")]
    InvalidArgument(String),
    #[error("domain events plugin is not registered in AppState")]
    NotConfigured,
    #[error("domain event store or runtime is unavailable")]
    Unavailable,
    #[error("unsupported domain event operation: {0}")]
    Unsupported(String),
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

kxed_core::impl_call_failure!(DomainEventError {
    DomainEventError::InvalidArgument(_) => ("domain_event_invalid_argument", Settled, BAD_REQUEST),
    DomainEventError::NotConfigured => ("domain_event_not_configured", NotExecuted, SERVICE_UNAVAILABLE),
    DomainEventError::Unavailable => ("domain_event_unavailable", NotExecuted, SERVICE_UNAVAILABLE),
    DomainEventError::Unsupported(_) => ("domain_event_unsupported", Settled, NOT_IMPLEMENTED),
    DomainEventError::Serialize { .. } => ("domain_event_serialize_failed", Settled, internal),
    DomainEventError::Deserialize { .. } => ("domain_event_deserialize_failed", Settled, internal),
    DomainEventError::Store { .. } => ("domain_event_store_failed", Indeterminate, internal),
    DomainEventError::Transport(_) => ("domain_event_transport_failed", Indeterminate, internal),
    DomainEventError::Handler { .. } => ("domain_event_handler_failed", Indeterminate, internal),
    DomainEventError::ConsumerGroupNotFound { .. } => (
        "domain_event_consumer_group_not_found",
        NotExecuted,
        SERVICE_UNAVAILABLE
    ),
});

impl From<DomainEventError> for PluginError {
    fn from(err: DomainEventError) -> Self {
        PluginError::message(err.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::DomainEventError;
    use kxed_core::{AppErr, CallFailure, FailureClass, StatusCode};

    #[test]
    fn domain_event_errors_implement_call_failure_and_app_err() {
        let cases = [
            (
                DomainEventError::InvalidArgument("bad topic".to_owned()),
                "domain_event_invalid_argument",
                FailureClass::Settled,
                StatusCode::BAD_REQUEST,
            ),
            (
                DomainEventError::NotConfigured,
                "domain_event_not_configured",
                FailureClass::NotExecuted,
                StatusCode::SERVICE_UNAVAILABLE,
            ),
            (
                DomainEventError::Unavailable,
                "domain_event_unavailable",
                FailureClass::NotExecuted,
                StatusCode::SERVICE_UNAVAILABLE,
            ),
            (
                DomainEventError::Unsupported("sql tx required".to_owned()),
                "domain_event_unsupported",
                FailureClass::Settled,
                StatusCode::NOT_IMPLEMENTED,
            ),
            (
                DomainEventError::serialize("order.created", "bad json"),
                "domain_event_serialize_failed",
                FailureClass::Settled,
                StatusCode::INTERNAL_SERVER_ERROR,
            ),
            (
                DomainEventError::deserialize("order.created", "eof"),
                "domain_event_deserialize_failed",
                FailureClass::Settled,
                StatusCode::INTERNAL_SERVER_ERROR,
            ),
            (
                DomainEventError::store("insert_outbox", "connection lost"),
                "domain_event_store_failed",
                FailureClass::Indeterminate,
                StatusCode::INTERNAL_SERVER_ERROR,
            ),
            (
                DomainEventError::Transport("peer reset".to_owned()),
                "domain_event_transport_failed",
                FailureClass::Indeterminate,
                StatusCode::INTERNAL_SERVER_ERROR,
            ),
            (
                DomainEventError::Handler {
                    consumer_group: "billing".to_owned(),
                    message: "timeout".to_owned(),
                },
                "domain_event_handler_failed",
                FailureClass::Indeterminate,
                StatusCode::INTERNAL_SERVER_ERROR,
            ),
            (
                DomainEventError::ConsumerGroupNotFound {
                    event_name: "orders.created".to_owned(),
                    consumer_group: "analytics".to_owned(),
                },
                "domain_event_consumer_group_not_found",
                FailureClass::NotExecuted,
                StatusCode::SERVICE_UNAVAILABLE,
            ),
        ];

        for (error, code, class, status) in cases {
            assert_eq!(CallFailure::code(&error), code);
            assert_eq!(CallFailure::class(&error), class);
            let app_err = AppErr::from(error);
            assert_eq!(app_err.code(), Some(code));
            assert_eq!(CallFailure::class(&app_err), class);
            assert_eq!(app_err.status(), status);
        }
    }
}
