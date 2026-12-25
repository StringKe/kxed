//! `kxed-view-core`: 零 `unsafe` 高性能 HTML 渲染、BlockSnapshot Diff 与细粒度响应式核心运行时。

#![forbid(unsafe_code)]

pub mod anchors;
pub mod assets;
pub mod block;
pub mod buffer;
pub mod cache;
pub mod elements;
pub mod reactive;
pub mod render;
pub mod wire;

pub use assets::{Asset, AssetCollector, Assets};
pub use block::{
    BlockArena, BlockSnapshot, DiffScratch, DynamicSlot, JS_MAX_SAFE_INTEGER, KeyedItemSnapshot,
    ListKey, PatchFlags, SnapshotRenderOp, TemplateDef, WireTemplateId, diff_blocks,
    diff_blocks_with_registry, diff_keyed_list, longest_increasing_subsequence,
};
pub use buffer::{
    AttrBag, AttrStr, HtmlBuffer, PreEscaped, encode_comment_key_into, escape_attr_into,
    escape_text_into, is_safe_attr_name, is_safe_url, is_url_attr,
};
pub use cache::{CacheKey, ComponentCache, DepEpoch, DepStore, DepTracker};
pub use elements::{GlobalAttributes, HtmlElement};
pub use reactive::{
    BindingTarget, BindingTree, EffectId, LiveCounts, Memo, MountBatch, MountOp, OwnerId,
    ReactiveLimits, RuntimeError, RuntimeId, ScopedRuntime, Signal, SlotId, batch,
    create_child_owner, dispose_owner, effect, emit_op, is_tls_empty, memo, on_cleanup, signal,
    try_effect, try_memo, try_signal, with_owner, with_runtime,
};
pub use render::{
    BoxView, CompiledView, DispatchOutcome, DynView, EvalMode, Event, EventHandler, EventPath,
    EventPathSegment, EventRegistry, EventScope, IntoOptionalAttr, Lazy, RenderAttrValue,
    RenderAttrs, RenderKey, RenderSink, RenderSsr, RenderSsrExt, ScopeHasher, View,
    call_event_handler,
};
pub use wire::{
    BinaryPatchFrame, HydrateManifest, JsonPatchFrame, KeyedPatchOp, PatchOp, WireTemplateDef,
};
