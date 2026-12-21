use super::{EmitOptions, RuntimeDeliveryMode, RuntimeEmitError, RuntimeEventEmitter};
use crate::event::codec::payload_bytes_capped;
use crate::event::{declared_event, Reject};
use kxed_core::event_bus::{
    EventDeliveryMode, EventEmitError, EventEmitFuture, EventEmitter, EventEnvelope,
};

impl EventEmitter for RuntimeEventEmitter {
    fn emit<'a>(&'a self, envelope: EventEnvelope) -> EventEmitFuture<'a> {
        Box::pin(async move {
            envelope.validate(self.max_hops)?;
            let Some(identity) = declared_event(&envelope.name) else {
                // 未在当前二进制声明 `#[event]` 的动态插件事件在完成信封与跳数校验后直接放行。
                return Ok(());
            };
            let payload = payload_bytes_capped(&envelope.payload, crate::fabric::MAX_PAYLOAD)
                .map_err(|(reject, reason)| match reject {
                    Reject::TooLarge => EventEmitError::Rejected {
                        event: envelope.name.clone(),
                        reason,
                    },
                    _ => EventEmitError::EncodeFailed(reason),
                })?;
            let max_hops = envelope.meta.effective_max_hops().min(self.max_hops);
            let mut options = EmitOptions::new()
                .with_max_hops(max_hops)
                .with_delivery(map_delivery(envelope.meta.delivery));
            if let Some(correlation_id) = envelope.meta.correlation_id {
                options = options.with_correlation_id(correlation_id);
            }
            if let Some(causation_id) = envelope.meta.causation_id {
                options = options.with_causation_id(causation_id);
            }
            self.emit_raw(identity, payload, options)
                .await
                .map_err(|error| map_emit_error(&envelope.name, error))
        })
    }
}

fn map_delivery(mode: EventDeliveryMode) -> RuntimeDeliveryMode {
    match mode {
        EventDeliveryMode::LocalOnly => RuntimeDeliveryMode::LocalOnly,
        EventDeliveryMode::Broadcast => RuntimeDeliveryMode::Broadcast,
        _ => RuntimeDeliveryMode::All,
    }
}

fn map_emit_error(event_name: &str, error: RuntimeEmitError) -> EventEmitError {
    match error {
        RuntimeEmitError::MaxHopsExceeded {
            event,
            depth,
            limit,
        } => EventEmitError::HopLimitExceeded {
            event: event.to_owned(),
            hop: depth,
            max_hops: limit,
        },
        RuntimeEmitError::ForbiddenOrigin { event } => EventEmitError::Rejected {
            event: event.to_owned(),
            reason: "emitting inside #[on(.., every_process)] is forbidden".to_owned(),
        },
        RuntimeEmitError::DurableStorageRequired { .. }
        | RuntimeEmitError::TransactionUnsupported { .. } => {
            EventEmitError::Unavailable(error.to_string())
        }
        RuntimeEmitError::Encode(reject) => EventEmitError::EncodeFailed(reject.to_string()),
        RuntimeEmitError::Emit(reject) => EventEmitError::Rejected {
            event: event_name.to_owned(),
            reason: reject.to_string(),
        },
        #[cfg(feature = "task")]
        RuntimeEmitError::Durable(inner) => EventEmitError::Unavailable(inner.to_string()),
    }
}
