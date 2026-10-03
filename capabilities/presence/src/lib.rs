#![cfg_attr(docsrs, feature(doc_cfg))]

mod config;
mod connections;
mod frame;
mod handler;
mod plugin;
mod runtime;
mod types;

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

#[cfg(test)]
mod tests;
