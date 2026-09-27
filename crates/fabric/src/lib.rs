//! kxed Fabric：成员、tell/ask、信用、session。不进应用 prelude。

mod ask_table;
mod auth;
mod budget;
mod codec;
mod config;
mod executor;
mod handle;
mod inbound;
mod membership;
mod metrics;
mod parts;
pub mod placement;
mod session;
mod task_gate;
mod task_load;
mod types;

pub use config::{ConfigError, FabricConfig, FabricDetector};
pub use handle::FabricHandle;
pub use handle::PLACEMENT_PROBE_TTL;
#[cfg(any(test, feature = "testing"))]
pub use handle::{tcp_pair, CountingHandler, EchoHandler};
pub use handle::{
    DegradedReason, LocalPushInstalled, PlacementAgreement, ResidentHosts, SchedulerPlacement,
};
pub use metrics::Metrics;
pub use parts::{EnvelopeParts, ReplyParts};
pub use session::{PresenceEntry, PresenceTable};
pub use task_gate::TaskAdmissionGates;
pub use task_load::TaskLoadSnapshot;
pub use types::*;

#[cfg(test)]
mod tests;
