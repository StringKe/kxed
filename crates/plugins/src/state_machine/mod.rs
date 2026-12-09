pub mod core;
pub mod runtime;
pub mod store;

mod config;
mod ctx;
mod error;
mod plugin;
mod tables;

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
pub use tables::StateMachineTables;
#[cfg(any(
    feature = "state-machine-sql",
    all(feature = "state-machine", feature = "seaorm")
))]
#[cfg_attr(
    docsrs,
    doc(cfg(any(
        feature = "state-machine-sql",
        all(feature = "state-machine", feature = "seaorm")
    )))
)]
pub use runtime::PendingTxTransition;
pub use runtime::{BoundMachine, StateMachineHandle, TypedRecord};
#[cfg(feature = "state-machine-redis")]
#[cfg_attr(docsrs, doc(cfg(feature = "state-machine-redis")))]
pub use store::RedisStateMachineStore;
#[cfg(any(
    feature = "state-machine-sql",
    all(feature = "state-machine", feature = "seaorm")
))]
#[cfg_attr(
    docsrs,
    doc(cfg(any(
        feature = "state-machine-sql",
        all(feature = "state-machine", feature = "seaorm")
    )))
)]
pub use store::SqlStateMachineStore;
pub use store::{
    CommitRequest, CommitResult, CreateResult, HistoryQuery, MachineRecord,
    MemoryStateMachineStore, StateMachineStore, StoreError, StoreFuture, TransitionRecord,
};
