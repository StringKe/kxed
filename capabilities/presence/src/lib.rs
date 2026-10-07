#![cfg_attr(docsrs, feature(doc_cfg))]

mod broadcast;
mod config;
mod connections;
mod frame;
mod handler;
mod plugin;
mod runtime;
mod types;

pub use broadcast::BroadcastError;
pub use config::PresenceConfig;
pub use connections::ConnMap;
pub use frame::{
    ClientFrame, EventFrameState, FrameDeliveryError, FrameJsonError, FrameRetentionLease,
    FrameSendError, FrameSink, FrameValidator,
};
pub use handler::PresenceHandler;
pub use plugin::{PresencePlugin, PresenceService};
pub use runtime::PresenceRuntime;
pub use types::{
    PresenceShutdownError, PresenceStartError, CONNECTION_OUTBOUND_CAPACITY, MAX_UID_BYTES,
};

/// Fabric 的 `UserPushError` 不进 kernel；`Unconfirmed` 与未来新增的变体都按「可能已送达」处理。
pub fn push_error(error: kxed_fabric::UserPushError) -> kxed_core::PushError {
    match error {
        kxed_fabric::UserPushError::Rejected(reject) => kxed_core::PushError::Rejected(reject),
        _ => kxed_core::PushError::Unconfirmed,
    }
}

#[cfg(test)]
mod tests;

#[cfg(doctest)]
#[doc = include_str!("../README.md")]
mod readme_examples {}
