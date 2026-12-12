//! 统一渲染核心：`RenderSsr`（严格 dyn-compatible）、`RenderSink`、`CompiledView` 与事件作用域。

mod attr_value;
mod attrs;
mod event;
mod key;
mod keyed_slot;
mod sink;
mod slot_ops;
mod ssr;
mod ssr_ext;
mod view;

pub use attr_value::RenderAttrValue;
pub use attrs::{IntoOptionalAttr, RenderAttrs};
pub use event::{
    call_event_handler, emit_event_id_for_path, intern_event_path, resolve_interned_event_path,
    DispatchOutcome, Event, EventHandler, EventPath, EventPathSegment, EventRegistry, EventScope,
    NoArgHandler, ScopeHasher, WithEventHandler, INTERNED_EVENT_ID_BIT,
};
pub use key::RenderKey;
pub use keyed_slot::KeyedSlotState;
pub use sink::RenderSink;
pub use slot_ops::{
    apply_branch_op, apply_component_op, apply_empty_branch_op, render_rcdata_slot,
    set_snapshot_layout, SlotOp,
};
pub use ssr::{BoxView, DynView, RenderSsr, RenderSsrExt};
pub use ssr_ext::Lazy;
pub use view::{CompiledView, EvalMode, View};
