//! `kxed-view`: 统一前端视图门面，整合 `kxed-view-core` 渲染/响应式运行时与 `kxed-view-macros` 的 `view!` 过程宏。

#![forbid(unsafe_code)]

pub use kxed_view_core::*;
pub use kxed_view_macros::view;

pub mod prelude {
    pub use kxed_view_core::{
        batch, diff_blocks, diff_keyed_list, effect, memo, on_cleanup, signal, with_runtime,
        Asset, AssetCollector, Assets, AttrBag, BinaryPatchFrame, BlockSnapshot, BoxView,
        CompiledView, ComponentCache, DepEpoch, DepStore, DepTracker, DynView, DynamicSlot,
        EvalMode, GlobalAttributes, HtmlBuffer, HtmlElement, IntoOptionalAttr, JsonPatchFrame,
        KeyedItemSnapshot, KeyedPatchOp, Lazy, ListKey, Memo, PatchFlags, PatchOp, PreEscaped,
        RenderAttrs, RenderSink, RenderSsr, RenderSsrExt, ScopedRuntime, Signal, SlotId, View,
        WireTemplateId,
    };
    pub use kxed_view_macros::view;
}
