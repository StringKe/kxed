#[cfg(feature = "state-machine-redis")]
#[cfg_attr(docsrs, doc(cfg(feature = "state-machine-redis")))]
pub use kxed_plugins::state_machine::RedisStateMachineStore;
pub use kxed_plugins::state_machine::{
    AfterTransitionEvent, AfterTransitionHook, AppCtxStateMachine, BoundMachine, BoxFuture,
    CommitRequest, CommitResult, CreateResult, EventKey, FireOptions, GuardCtx, HistoryQuery,
    MachineBuilder, MachineDefinition, MachineRecord, MemoryStateMachineStore, StateKey,
    StateMachineBackendKind, StateMachineCapability, StateMachineConfig, StateMachineError,
    StateMachineHandle, StateMachinePlugin, StateMachineStore, StateMachineTables, StoreError,
    StoreFuture, TransitionGuard, TransitionOutcome, TransitionRecord, TransitionRule, TypedRecord,
};
#[cfg(any(
    feature = "state-machine-sql",
    feature = "seaorm-sqlite",
    feature = "seaorm-postgres",
    feature = "seaorm-mysql"
))]
#[cfg_attr(
    docsrs,
    doc(cfg(any(
        feature = "state-machine-sql",
        feature = "seaorm-sqlite",
        feature = "seaorm-postgres",
        feature = "seaorm-mysql"
    )))
)]
pub use kxed_plugins::state_machine::{PendingTxTransition, SqlStateMachineStore};
