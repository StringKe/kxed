#![doc = include_str!("../README.md")]

mod actor;
mod contract;
mod declaration;
mod error;
mod fence;
mod id;
mod kind;
mod metrics;
mod placement;
mod plugin;
mod reference;
mod service;
mod settings;
mod table;
mod wire;

pub use contract::{DeactivateReason, Resident, ResidentCtx, ResidentFuture, IDLE_TIMEOUT_UNSET};
pub use error::{ResidentCallError, ResidentError, ResidentIdentity, ResidentRegistrationError};
pub use id::{ResidentId, ResidentIdError, MAX_RESIDENT_ID_BYTES};
pub use kxed_macros::resident;
pub use metrics::ResidentMetricsSnapshot;
pub use placement::PlacementMetricsSnapshot;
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
pub use service::inbound::{dispatch_call, dispatch_notify, dispatch_release, erased_resident};
#[doc(hidden)]
pub use wire::{
    decode_bounded, encode_bounded, ResidentCallFrame, ResidentCallReply, ResidentReleaseFrame,
    ResidentReleaseOutcome, ResidentReleaseReply, WireError, MAX_PAYLOAD as WIRE_MAX_PAYLOAD,
};

#[doc(hidden)]
pub use inventory as __inventory;
#[doc(hidden)]
pub use kind::__resident_kind_of;
#[doc(hidden)]
pub use serde as __serde;
