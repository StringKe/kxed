#![doc = include_str!("../README.md")]
#![cfg_attr(docsrs, feature(doc_cfg))]

pub mod core;
pub mod runtime;
pub mod store;

mod config;
mod ctx;
mod error;
mod plugin;

#[cfg(test)]
mod tests;

pub use config::{StateMachineBackendKind, StateMachineConfig};
pub use core::{
    AfterTransitionEvent, AfterTransitionHook, BoxFuture, EventKey, FireOptions, GuardCtx,
    MachineBuilder, MachineDefinition, StateKey, TransitionGuard, TransitionOutcome,
    TransitionRule,
};
pub use ctx::AppCtxStateMachine;
pub use error::StateMachineError;
pub use plugin::{StateMachineCapability, StateMachinePlugin};
#[cfg(feature = "storage-sql")]
#[cfg_attr(docsrs, doc(cfg(feature = "storage-sql")))]
pub use runtime::PendingTxTransition;
pub use runtime::{BoundMachine, StateMachineHandle, TypedRecord};
#[cfg(feature = "storage-redis")]
#[cfg_attr(docsrs, doc(cfg(feature = "storage-redis")))]
pub use store::RedisStateMachineStore;
#[cfg(feature = "storage-sql")]
#[cfg_attr(docsrs, doc(cfg(feature = "storage-sql")))]
pub use store::SqlStateMachineStore;
pub use store::{
    CommitRequest, CommitResult, CreateResult, HistoryQuery, MachineRecord,
    MemoryStateMachineStore, StateMachineStore, StoreError, StoreFuture, TransitionRecord,
};
