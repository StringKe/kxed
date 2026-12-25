//! 统一渲染核心：`RenderSsr`（严格 dyn-compatible）、`RenderSink`、`CompiledView` 与事件作用域。

mod attr_value;
mod attrs;
#[cfg(feature = "axum")]
mod axum;
mod event;
mod event_scope;
mod key;
mod keyed_slot;
mod sink;
mod slot_ops;
mod ssr;
mod ssr_ext;
mod tuple;
mod view;

pub use attr_value::RenderAttrValue;
pub use attrs::{IntoOptionalAttr, RenderAttrs};
pub use event::{
    DispatchOutcome, Event, EventHandler, EventPath, EventPathSegment, EventRegistry,
    INTERNED_EVENT_ID_BIT, NoArgHandler, REGISTRY_EVENT_ID_BIT, WithEventHandler,
    call_event_handler, emit_event_id_for_path, intern_event_path, resolve_interned_event_path,
};
pub use event_scope::{EventScope, ScopeHasher};
pub use key::{RenderKey, SinkPathKey};
pub use keyed_slot::KeyedSlotState;
pub use sink::RenderSink;
pub use slot_ops::{
    SlotOp, apply_branch_op, apply_component_op, apply_empty_branch_op, render_rcdata_attr_slot,
    render_rcdata_slot, render_rcdata_spread_slot, set_snapshot_layout,
};
pub use ssr::{BoxView, DynView, Lazy, RenderSsr, RenderSsrExt};
pub use view::{CompiledView, EvalMode, View};
