use super::attr_value::RenderAttrValue;
use super::attrs::RenderAttrs;
use super::event::{Event, EventPathSegment};
use super::event_scope::EventScope;
use super::sink::RenderSink;
use super::ssr::RenderSsr;
use super::view::{EvalMode, View};
use crate::assets::AssetCollector;
use crate::block::{BlockSnapshot, DynamicSlot, SnapshotRenderOp};
use crate::buffer::HtmlBuffer;

#[doc(hidden)]
#[inline]
pub fn render_rcdata_slot<T: RenderSsr + ?Sized>(val: &T) -> DynamicSlot {
    let mut buf = HtmlBuffer::new();
    let mut assets = AssetCollector::new();
    let mut sink = RenderSink::ssr_clean(&mut buf, &mut assets);
    sink.with_rcdata(|sink| val.render_to(sink));
    DynamicSlot::RawHtml(buf.into_string())
}

#[doc(hidden)]
#[inline]
pub fn render_rcdata_attr_slot<T: RenderAttrValue + ?Sized>(
    val: &T,
    prefix: &'static str,
) -> DynamicSlot {
    let mut buf = HtmlBuffer::new();
    val.write_attr_to(prefix, &mut buf);
    DynamicSlot::RawHtml(buf.into_string())
}

#[doc(hidden)]
#[inline]
pub fn render_rcdata_spread_slot<T: RenderAttrs + ?Sized>(val: &T) -> DynamicSlot {
    let mut buf = HtmlBuffer::new();
    val.write_attrs_to(&mut buf);
    DynamicSlot::RawHtml(buf.into_string())
}

/// 供 `view!` 宏实现 $O(n)$ 线性单份展开的内部统一槽位分发操作。
#[doc(hidden)]
pub enum SlotOp<'a, 'b> {
    Ssr(&'a mut RenderSink<'b>),
    Snapshot(&'a mut BlockSnapshot),
    EvalSlot(&'a mut Option<DynamicSlot>),
    CountEventMatches {
        handler_id: u32,
        scope: EventScope,
        matches: &'a mut u32,
    },
    DispatchEvent {
        handler_id: u32,
        event: &'a Event,
        scope: EventScope,
        dispatched: &'a mut bool,
    },
    CountByPath {
        target_segments: &'a [EventPathSegment],
        depth: usize,
        target_local_id: u32,
        matches: &'a mut u32,
    },
    DispatchByPath {
        target_segments: &'a [EventPathSegment],
        depth: usize,
        target_local_id: u32,
        event: &'a Event,
        dispatched: &'a mut bool,
    },
}

#[doc(hidden)]
#[inline]
pub fn apply_branch_op<V: View>(
    view: &V,
    slot_id: u32,
    branch_id: u32,
    has_events: bool,
    op: SlotOp<'_, '_>,
) {
    match op {
        SlotOp::Ssr(sink) => {
            if has_events {
                sink.with_branch_scope(slot_id, branch_id, |sink| view.render_to(sink));
            } else {
                view.render_to(sink);
            }
        }
        SlotOp::Snapshot(snap) => {
            snap.push_slot(DynamicSlot::Branch {
                branch_id,
                html: String::new(),
                inner: Some(Box::new(view.snapshot())),
            });
        }
        SlotOp::EvalSlot(out) => {
            *out = Some(DynamicSlot::Branch {
                branch_id,
                html: String::new(),
                inner: Some(Box::new(view.snapshot())),
            });
        }
        SlotOp::CountEventMatches {
            handler_id,
            scope,
            matches,
        } => {
            if *matches <= 1 {
                let child_scope = scope.enter_branch(slot_id, branch_id);
                let mut child_supported = false;
                view.eval(EvalMode::CountEventMatches {
                    handler_id,
                    scope: child_scope,
                    matches,
                    supported: &mut child_supported,
                });
            }
        }
        SlotOp::DispatchEvent {
            handler_id,
            event,
            scope,
            dispatched,
        } => {
            if !*dispatched {
                let child_scope = scope.enter_branch(slot_id, branch_id);
                view.eval(EvalMode::DispatchEvent {
                    handler_id,
                    event,
                    scope: child_scope,
                    dispatched,
                });
            }
        }
        SlotOp::CountByPath {
            target_segments,
            depth,
            target_local_id,
            matches,
        } => {
            if *matches <= 1
                && target_segments.get(depth)
                    == Some(&EventPathSegment::Branch { slot_id, branch_id })
            {
                let mut child_supported = false;
                view.eval(EvalMode::CountByPath {
                    target_segments,
                    depth: depth + 1,
                    target_local_id,
                    matches,
                    supported: &mut child_supported,
                });
            }
        }
        SlotOp::DispatchByPath {
            target_segments,
            depth,
            target_local_id,
            event,
            dispatched,
        } => {
            if !*dispatched
                && target_segments.get(depth)
                    == Some(&EventPathSegment::Branch { slot_id, branch_id })
            {
                view.eval(EvalMode::DispatchByPath {
                    target_segments,
                    depth: depth + 1,
                    target_local_id,
                    event,
                    dispatched,
                });
            }
        }
    }
}

#[doc(hidden)]
#[inline]
pub fn apply_empty_branch_op(op: SlotOp<'_, '_>) {
    match op {
        SlotOp::Ssr(_)
        | SlotOp::CountEventMatches { .. }
        | SlotOp::DispatchEvent { .. }
        | SlotOp::CountByPath { .. }
        | SlotOp::DispatchByPath { .. } => {}
        SlotOp::Snapshot(snap) => {
            snap.push_slot(DynamicSlot::Branch {
                branch_id: 0,
                html: String::new(),
                inner: None,
            });
        }
        SlotOp::EvalSlot(out) => {
            *out = Some(DynamicSlot::Branch {
                branch_id: 0,
                html: String::new(),
                inner: None,
            });
        }
    }
}

#[doc(hidden)]
#[inline]
pub fn apply_component_op<V: View>(comp: &V, slot_id: u32, op: SlotOp<'_, '_>) {
    match op {
        SlotOp::Ssr(sink) => {
            sink.with_component_scope(slot_id, |sink| comp.render_to(sink));
        }
        SlotOp::Snapshot(snap) => {
            snap.push_slot(DynamicSlot::Component {
                html: String::new(),
                inner: Box::new(comp.snapshot()),
            });
        }
        SlotOp::EvalSlot(out) => {
            *out = Some(DynamicSlot::Component {
                html: String::new(),
                inner: Box::new(comp.snapshot()),
            });
        }
        SlotOp::CountEventMatches {
            handler_id,
            scope,
            matches,
        } => {
            if *matches <= 1 {
                let child_scope = scope.enter_component(slot_id);
                let mut child_supported = false;
                comp.eval(EvalMode::CountEventMatches {
                    handler_id,
                    scope: child_scope,
                    matches,
                    supported: &mut child_supported,
                });
            }
        }
        SlotOp::DispatchEvent {
            handler_id,
            event,
            scope,
            dispatched,
        } => {
            if !*dispatched {
                let child_scope = scope.enter_component(slot_id);
                comp.eval(EvalMode::DispatchEvent {
                    handler_id,
                    event,
                    scope: child_scope,
                    dispatched,
                });
            }
        }
        SlotOp::CountByPath {
            target_segments,
            depth,
            target_local_id,
            matches,
        } => {
            if *matches <= 1
                && target_segments.get(depth) == Some(&EventPathSegment::Component { slot_id })
            {
                let mut child_supported = false;
                comp.eval(EvalMode::CountByPath {
                    target_segments,
                    depth: depth + 1,
                    target_local_id,
                    matches,
                    supported: &mut child_supported,
                });
            }
        }
        SlotOp::DispatchByPath {
            target_segments,
            depth,
            target_local_id,
            event,
            dispatched,
        } => {
            if !*dispatched
                && target_segments.get(depth) == Some(&EventPathSegment::Component { slot_id })
            {
                comp.eval(EvalMode::DispatchByPath {
                    target_segments,
                    depth: depth + 1,
                    target_local_id,
                    event,
                    dispatched,
                });
            }
        }
    }
}

#[doc(hidden)]
#[inline]
pub fn set_snapshot_layout(
    snap: &mut BlockSnapshot,
    statics: &'static [&'static str],
    render_ops: &'static [SnapshotRenderOp],
) {
    snap.set_layout(statics, render_ops);
}
