#![doc = include_str!("../README.md")]
#![cfg_attr(docsrs, feature(doc_cfg))]

mod actor;
mod commands;
mod contract;
mod ctx;
mod error;
mod fence;
#[cfg(feature = "fuzz")]
#[doc(hidden)]
pub mod fuzz_entry;
mod id;
mod jitter;
mod message;
mod metrics;
mod ownership;
mod payload;
mod placement;
mod plugin;
mod probe;
mod reference;
mod registration;
mod service;
mod settings;
mod sync;
mod table;
mod wire;

pub(crate) use contract::ResidentFuture;
pub use contract::{DeactivateReason, Resident, ResidentCtx, IDLE_TIMEOUT_UNSET};
pub use ctx::AppCtxResidents;
pub use error::{DeclaredResident, ResidentCallError, ResidentError, ResidentRegistrationError};
pub use id::{ResidentId, ResidentIdError, MAX_RESIDENT_ID_BYTES};
pub use kxed_macros::{handles, resident};
#[doc(hidden)]
pub use message::{
    accepts_message, decode_reply, decodes, dispatch_message, encode_message, erased_handle,
    resident_wire_shape, MessageHandlerRegistration, ResidentCall, ResidentReply,
};
pub use message::{Handles, HandlesAttribute, ResidentMessage};
pub use metrics::ResidentMetricsSnapshot;
pub use ownership::OwnershipToken;
pub use placement::{PlacementMetricsSnapshot, PlacementWatch};
#[doc(hidden)]
pub use plugin::{check_hosting, claim_span};
pub use plugin::{ResidentCapability, ResidentPlugin};
#[doc(hidden)]
pub use probe::__ResidentResult;
pub use reference::{ResidentCallFuture, ResidentNotifyFuture, ResidentRef};
pub use registration::MAX_RESIDENT_MESSAGE_BYTES;
pub use service::ResidentService;
pub use settings::{
    ResidentCallRetry, ResidentSettingBound, ResidentSettingRule, ResidentSettings,
    ResidentSettingsError, MAX_RESIDENT_CALL_ATTEMPTS, MAX_RESIDENT_CALL_INITIAL_BACKOFF,
    MAX_RESIDENT_CALL_MAX_BACKOFF, MAX_RESIDENT_CALL_TIMEOUT, MAX_RESIDENT_CLAIM_CONCURRENCY,
    MAX_RESIDENT_CLAIM_GRACE, MAX_RESIDENT_DEACTIVATE_TIMEOUT, MAX_RESIDENT_IDLE_TIMEOUT,
    MAX_RESIDENT_ID_BUDGET, MAX_RESIDENT_INSTANCES, MAX_RESIDENT_LEASE_DURATION,
    MAX_RESIDENT_LEASE_RENEW_INTERVAL, MAX_RESIDENT_MAILBOX, MAX_RESIDENT_MAILBOX_BYTES,
    MAX_RESIDENT_REDIRECTS, MAX_RESIDENT_RELEASE_TIMEOUT,
};

#[doc(hidden)]
pub use registration::{validate_residents, ResidentRegistration};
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
pub use kxed_core::{
    key_of, AppErr as __AppErr, WireShape as __WireShape, WireSurface as __WireSurface,
};
#[doc(hidden)]
pub use serde as __serde;
