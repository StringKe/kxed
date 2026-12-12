use super::event::{Event, EventPathSegment};
use super::event_scope::EventScope;
use super::key::RenderKey;
use super::sink::RenderSink;
use super::slot_ops::SlotOp;
use super::view::{EvalMode, View};
use crate::block::{BlockSnapshot, DynamicSlot, KeyedItemSnapshot};

/// 供 `view!` 宏 `@for` 单份线性展开使用的零分配循环状态机。
#[doc(hidden)]
pub enum KeyedSlotState<'a, 'b> {
    Ssr {
        sink: &'a mut RenderSink<'b>,
        slot_id: u32,
        emit_anchors: bool,
        has_events: bool,
    },
    Snapshot {
        target: &'a mut BlockSnapshot,
        items: Vec<KeyedItemSnapshot>,
    },
    EvalSlot {
        out: &'a mut Option<DynamicSlot>,
        items: Vec<KeyedItemSnapshot>,
    },
    CountEventMatches {
        handler_id: u32,
        scope: EventScope,
        matches: &'a mut u32,
        slot_id: u32,
    },
    DispatchEvent {
        handler_id: u32,
        event: &'a Event,
        scope: EventScope,
        dispatched: &'a mut bool,
        slot_id: u32,
    },
    CountByPath {
        target_segments: &'a [EventPathSegment],
        depth: usize,
        target_local_id: u32,
        matches: &'a mut u32,
        slot_id: u32,
    },
    DispatchByPath {
        target_segments: &'a [EventPathSegment],
        depth: usize,
        target_local_id: u32,
        event: &'a Event,
        dispatched: &'a mut bool,
        slot_id: u32,
    },
}

impl<'a, 'b> KeyedSlotState<'a, 'b> {
    #[inline(always)]
    pub fn new(
        op: SlotOp<'a, 'b>,
        cap_hint: usize,
        slot_id: u32,
        emit_anchors: bool,
        has_events: bool,
    ) -> Self {
        match op {
            SlotOp::Ssr(sink) => {
                let emit = emit_anchors && sink.should_emit_anchors();
                Self::Ssr {
                    sink,
                    slot_id,
                    emit_anchors: emit,
                    has_events,
                }
            }
            SlotOp::Snapshot(target) => Self::Snapshot {
                target,
                items: Vec::with_capacity(cap_hint),
            },
            SlotOp::EvalSlot(out) => Self::EvalSlot {
                out,
                items: Vec::with_capacity(cap_hint),
            },
            SlotOp::CountEventMatches {
                handler_id,
                scope,
                matches,
            } => Self::CountEventMatches {
                handler_id,
                scope,
                matches,
                slot_id,
            },
            SlotOp::DispatchEvent {
                handler_id,
                event,
                scope,
                dispatched,
            } => Self::DispatchEvent {
                handler_id,
                event,
                scope,
                dispatched,
                slot_id,
            },
            SlotOp::CountByPath {
                target_segments,
                depth,
                target_local_id,
                matches,
            } => Self::CountByPath {
                target_segments,
                depth,
                target_local_id,
                matches,
                slot_id,
            },
            SlotOp::DispatchByPath {
                target_segments,
                depth,
                target_local_id,
                event,
                dispatched,
            } => Self::DispatchByPath {
                target_segments,
                depth,
                target_local_id,
                event,
                dispatched,
                slot_id,
            },
        }
    }

    #[inline(always)]
    pub fn visit<K: RenderKey + ?Sized, V: View>(&mut self, key: &K, item: &V) {
        match self {
            Self::Ssr {
                sink,
                slot_id,
                emit_anchors,
                has_events,
            } => {
                if *has_events {
                    let emit = *emit_anchors;
                    sink.with_keyed_scope(*slot_id, key, |sink| {
                        if emit {
                            key.with_encoded_key(|encoded| {
                                sink.buf.push_static("<!--kx:k:");
                                sink.buf.push_raw(encoded);
                                sink.buf.push_static("-->");
                                item.render_to(sink);
                                sink.buf.push_static("<!--/kx:k:");
                                sink.buf.push_raw(encoded);
                                sink.buf.push_static("-->");
                            });
                        } else {
                            item.render_to(sink);
                        }
                    });
                } else if *emit_anchors {
                    key.with_encoded_key(|encoded| {
                        sink.buf.push_static("<!--kx:k:");
                        sink.buf.push_raw(encoded);
                        sink.buf.push_static("-->");
                        item.render_to(sink);
                        sink.buf.push_static("<!--/kx:k:");
                        sink.buf.push_raw(encoded);
                        sink.buf.push_static("-->");
                    });
                } else {
                    item.render_to(sink);
                }
            }
            Self::Snapshot { items, .. } | Self::EvalSlot { items, .. } => {
                items.push(KeyedItemSnapshot {
                    key: key.to_list_key(),
                    html: String::new(),
                    snapshot: item.snapshot(),
                });
            }
            Self::CountEventMatches {
                handler_id,
                scope,
                matches,
                slot_id,
            } => {
                if **matches <= 1 {
                    let child_scope = scope.enter_keyed(*slot_id, key);
                    let mut child_supported = false;
                    item.eval(EvalMode::CountEventMatches {
                        handler_id: *handler_id,
                        scope: child_scope,
                        matches,
                        supported: &mut child_supported,
                    });
                }
            }
            Self::DispatchEvent {
                handler_id,
                event,
                scope,
                dispatched,
                slot_id,
            } => {
                if !**dispatched {
                    let child_scope = scope.enter_keyed(*slot_id, key);
                    item.eval(EvalMode::DispatchEvent {
                        handler_id: *handler_id,
                        event,
                        scope: child_scope,
                        dispatched,
                    });
                }
            }
            Self::CountByPath {
                target_segments,
                depth,
                target_local_id,
                matches,
                slot_id,
            } => {
                if **matches <= 1 {
                    if let Some(EventPathSegment::Keyed {
                        slot_id: target_slot,
                        key: target_key,
                    }) = target_segments.get(*depth)
                    {
                        if *target_slot == *slot_id && key.matches_list_key(target_key) {
                            let mut child_supported = false;
                            item.eval(EvalMode::CountByPath {
                                target_segments,
                                depth: *depth + 1,
                                target_local_id: *target_local_id,
                                matches,
                                supported: &mut child_supported,
                            });
                        }
                    }
                }
            }
            Self::DispatchByPath {
                target_segments,
                depth,
                target_local_id,
                event,
                dispatched,
                slot_id,
            } => {
                if !**dispatched {
                    if let Some(EventPathSegment::Keyed {
                        slot_id: target_slot,
                        key: target_key,
                    }) = target_segments.get(*depth)
                    {
                        if *target_slot == *slot_id && key.matches_list_key(target_key) {
                            item.eval(EvalMode::DispatchByPath {
                                target_segments,
                                depth: *depth + 1,
                                target_local_id: *target_local_id,
                                event,
                                dispatched,
                            });
                        }
                    }
                }
            }
        }
    }

    #[inline(always)]
    pub fn finish(self) {
        match self {
            Self::Ssr { .. }
            | Self::CountEventMatches { .. }
            | Self::DispatchEvent { .. }
            | Self::CountByPath { .. }
            | Self::DispatchByPath { .. } => {}
            Self::Snapshot { target, items } => {
                target.push_slot(DynamicSlot::KeyedList(items));
            }
            Self::EvalSlot { out, items } => {
                *out = Some(DynamicSlot::KeyedList(items));
            }
        }
    }
}
