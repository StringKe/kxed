//! 零 `unsafe`、线程安全隔离的细粒度响应式运行时（C1/C2/C3 契约保证）。

mod binding;
mod handles;
mod ops;
mod runtime;
mod scope;
mod types;

pub use binding::{BindingTarget, BindingTree, MountBatch, MountOp};
pub use ops::{
    batch, create_child_owner, dispose_owner, effect, emit_op, memo, on_cleanup, signal,
    try_effect, try_memo, try_signal, with_owner,
};
pub use runtime::{LiveCounts, ScopedRuntime};
pub use scope::{is_tls_empty, with_runtime};
pub use types::{EffectId, Memo, OwnerId, ReactiveLimits, RuntimeError, RuntimeId, Signal, SlotId};
