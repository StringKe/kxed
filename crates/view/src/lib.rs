#![doc = include_str!("../README.md")]
#![forbid(unsafe_code)]

pub use kxed_view_core::*;
pub use kxed_view_macros::view;

pub mod prelude {
    pub use kxed_view_core::{
        Asset, AssetCollector, Assets, AttrBag, BinaryPatchFrame, BlockSnapshot, BoxView,
        CompiledView, ComponentCache, DepEpoch, DepStore, DepTracker, DynView, DynamicSlot,
        EvalMode, GlobalAttributes, HtmlBuffer, HtmlElement, IntoOptionalAttr, JsonPatchFrame,
        KeyedItemSnapshot, KeyedPatchOp, Lazy, ListKey, Memo, PatchFlags, PatchOp, PreEscaped,
        RenderAttrs, RenderSink, RenderSsr, RenderSsrExt, ScopedRuntime, Signal, SlotId, View,
        WireTemplateId, batch, diff_blocks, diff_keyed_list, effect, memo, on_cleanup, signal,
        with_runtime,
    };
    pub use kxed_view_macros::view;
}
