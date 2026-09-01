#![doc = include_str!("../README.md")]

mod actor;
mod contract;
mod declaration;
mod error;
mod id;
mod metrics;
mod plugin;
mod reference;
mod service;
mod settings;
mod table;

pub use contract::{DeactivateReason, Resident, ResidentCtx, ResidentFuture};
pub use error::{ResidentCallError, ResidentError, ResidentRegistrationError};
pub use id::{ResidentId, ResidentIdError, MAX_RESIDENT_ID_BYTES};
pub use kxed_macros::resident;
pub use metrics::ResidentMetricsSnapshot;
pub use plugin::{ResidentCapability, ResidentPlugin};
pub use reference::ResidentRef;
pub use service::ResidentService;
pub use settings::{
    ResidentSettings, ResidentSettingsError, MAX_RESIDENT_CALL_TIMEOUT, MAX_RESIDENT_CLAIM_GRACE,
    MAX_RESIDENT_DEACTIVATE_TIMEOUT, MAX_RESIDENT_IDLE_TIMEOUT, MAX_RESIDENT_ID_BUDGET,
    MAX_RESIDENT_INSTANCES, MAX_RESIDENT_LEASE_TICK, MAX_RESIDENT_LEASE_TTL, MAX_RESIDENT_MAILBOX,
    MAX_RESIDENT_REDIRECTS, MAX_RESIDENT_RELEASE_TIMEOUT,
};

#[doc(hidden)]
pub use declaration::{validate_residents, ResidentDecl};

#[doc(hidden)]
pub use inventory as __inventory;
#[doc(hidden)]
pub use serde as __serde;
