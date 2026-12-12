use super::keyed::{
    diff_keyed_list_scoped, has_oversized_wire_key, materialize_keyed_list_inner_html,
};
use super::{BlockSnapshot, DiffScratch, DynamicSlot};
use crate::render::{EventPathSegment, EventRegistry};
use crate::wire::PatchOp;
use smallvec::SmallVec;

#[inline]
pub(super) fn is_full_sync_ops(ops: &[PatchOp]) -> bool {
    ops.len() == 1 && matches!(ops[0], PatchOp::FullSync { .. })
}

#[inline]
fn materialize_or_inline(
    inline_html: &str,
    snapshot: Option<&BlockSnapshot>,
    event_path: &mut SmallVec<[EventPathSegment; 4]>,
    registry: Option<&mut EventRegistry>,
) -> String {
    if !inline_html.is_empty() {
        inline_html.to_owned()
    } else if let Some(snap) = snapshot {
        snap.materialize_html_at_path_opt_registry(event_path, registry)
    } else {
        String::new()
    }
}

/// 对比两个 `BlockSnapshot` 产出最小 `PatchOp` 列表（仅遍历动态槽位）。
pub fn diff_blocks(
    old: &BlockSnapshot,
    new: &BlockSnapshot,
    scratch: &mut DiffScratch,
) -> Vec<PatchOp> {
    let mut ops = Vec::new();
    let mut event_path = SmallVec::new();
    diff_blocks_into(old, new, &mut event_path, None, scratch, &mut ops);
    ops
}

/// 对比两个 `BlockSnapshot` 并在物化新分支/列表项时写入指定页级 `EventRegistry`。
pub fn diff_blocks_with_registry(
    old: &BlockSnapshot,
    new: &BlockSnapshot,
    scratch: &mut DiffScratch,
    registry: &mut EventRegistry,
) -> Vec<PatchOp> {
    let mut ops = Vec::new();
    let mut event_path = SmallVec::new();
    diff_blocks_into(old, new, &mut event_path, Some(registry), scratch, &mut ops);
    ops
}

pub(super) fn diff_blocks_into(
    old: &BlockSnapshot,
    new: &BlockSnapshot,
    event_path: &mut SmallVec<[EventPathSegment; 4]>,
    mut registry: Option<&mut EventRegistry>,
    scratch: &mut DiffScratch,
    out: &mut Vec<PatchOp>,
) {
    if !old.has_same_layout(new) || old.slots.len() != new.slots.len() {
        out.clear();
        out.push(PatchOp::FullSync {
            html: new.materialize_html_at_path_opt_registry(event_path, registry),
        });
        return;
    }

    for (idx, (o, n)) in old.slots.iter().zip(new.slots.iter()).enumerate() {
        let slot = idx as u32;
        match (o, n) {
            (
                DynamicSlot::Text(_) | DynamicSlot::UIntText(_) | DynamicSlot::IntText(_),
                DynamicSlot::Text(_) | DynamicSlot::UIntText(_) | DynamicSlot::IntText(_),
            ) => {
                if let Some(text) = super::slot::diff_text_slot(o, n) {
                    out.push(PatchOp::SetText { slot, text });
                }
            }
            (DynamicSlot::RawHtml(oh), DynamicSlot::RawHtml(nh)) if oh == nh => {}
            (DynamicSlot::DynamicView(ov), DynamicSlot::DynamicView(nv)) if ov == nv => {}
            (DynamicSlot::DynamicList(ol), DynamicSlot::DynamicList(nl)) if ol == nl => {}
            (DynamicSlot::RawHtml(_), DynamicSlot::RawHtml(_))
            | (DynamicSlot::DynamicView(_), DynamicSlot::DynamicView(_))
            | (DynamicSlot::DynamicList(_), DynamicSlot::DynamicList(_)) => {
                out.clear();
                out.push(PatchOp::FullSync {
                    html: new.materialize_html_at_path_opt_registry(event_path, registry),
                });
                return;
            }
            (
                DynamicSlot::Attr {
                    name: on,
                    value: ov,
                },
                DynamicSlot::Attr {
                    name: nn,
                    value: nv,
                },
            ) => {
                if on != nn || ov != nv {
                    match nv {
                        Some(val) => out.push(PatchOp::SetAttr {
                            slot,
                            name: nn.as_str().to_owned(),
                            value: val.clone(),
                            force: false,
                        }),
                        None => out.push(PatchOp::RemoveAttr {
                            slot,
                            name: nn.as_str().to_owned(),
                        }),
                    }
                }
            }
            (
                DynamicSlot::AttrUInt {
                    name: on,
                    value: ov,
                },
                DynamicSlot::AttrUInt {
                    name: nn,
                    value: nv,
                },
            ) => {
                if on != nn || ov != nv {
                    out.push(PatchOp::SetAttr {
                        slot,
                        name: nn.as_str().to_owned(),
                        value: nv.to_string(),
                        force: false,
                    });
                }
            }
            (
                DynamicSlot::AttrInt {
                    name: on,
                    value: ov,
                },
                DynamicSlot::AttrInt {
                    name: nn,
                    value: nv,
                },
            ) => {
                if on != nn || ov != nv {
                    out.push(PatchOp::SetAttr {
                        slot,
                        name: nn.as_str().to_owned(),
                        value: nv.to_string(),
                        force: false,
                    });
                }
            }
            (
                DynamicSlot::BoolAttr {
                    name: on,
                    enabled: oe,
                },
                DynamicSlot::BoolAttr {
                    name: nn,
                    enabled: ne,
                },
            ) => {
                if on != nn || oe != ne {
                    out.push(PatchOp::SetBoolProp {
                        slot,
                        name: nn.as_str().to_owned(),
                        enabled: *ne,
                    });
                }
            }
            (DynamicSlot::Spread(ob), DynamicSlot::Spread(nb)) => {
                if ob != nb {
                    // 移除旧包中已消失的属性
                    for (k, _) in ob.entries() {
                        if !nb.entries().iter().any(|(nk, _)| nk == k) {
                            out.push(PatchOp::RemoveAttr {
                                slot,
                                name: k.as_str().to_owned(),
                            });
                        }
                    }
                    // 更新或新增属性
                    for (k, nv) in nb.entries() {
                        let unchanged = ob.entries().iter().any(|(ok, ov)| ok == k && ov == nv);
                        if !unchanged {
                            match nv {
                                Some(val) => out.push(PatchOp::SetAttr {
                                    slot,
                                    name: k.as_str().to_owned(),
                                    value: val.as_str().to_owned(),
                                    force: false,
                                }),
                                None => out.push(PatchOp::SetBoolProp {
                                    slot,
                                    name: k.as_str().to_owned(),
                                    enabled: true,
                                }),
                            }
                        }
                    }
                }
            }
            (
                DynamicSlot::Branch {
                    branch_id: ob,
                    inner: oi,
                    ..
                },
                DynamicSlot::Branch {
                    branch_id: nb,
                    html: nh,
                    inner: ni,
                },
            ) => {
                event_path.push(EventPathSegment::Branch {
                    slot_id: slot,
                    branch_id: *nb,
                });
                if ob != nb {
                    let html = materialize_or_inline(
                        nh,
                        ni.as_deref(),
                        event_path,
                        registry.as_deref_mut(),
                    );
                    out.push(PatchOp::ReplaceBlock { slot, html });
                } else if let (Some(os), Some(ns)) = (oi, ni) {
                    let mut sub = Vec::new();
                    diff_blocks_into(
                        os,
                        ns,
                        event_path,
                        registry.as_deref_mut(),
                        scratch,
                        &mut sub,
                    );
                    if is_full_sync_ops(&sub) {
                        let html = materialize_or_inline(
                            nh,
                            Some(ns),
                            event_path,
                            registry.as_deref_mut(),
                        );
                        out.push(PatchOp::ReplaceBlock { slot, html });
                    } else if !sub.is_empty() {
                        out.push(PatchOp::PatchChild { slot, ops: sub });
                    }
                }
                event_path.pop();
            }
            (DynamicSlot::KeyedList(ol), DynamicSlot::KeyedList(nl)) => {
                if has_oversized_wire_key(ol, nl) {
                    if ol != nl {
                        let html = materialize_keyed_list_inner_html(
                            nl,
                            slot,
                            event_path,
                            registry.as_deref_mut(),
                        );
                        out.push(PatchOp::ReplaceBlock { slot, html });
                    }
                } else {
                    let list_ops = diff_keyed_list_scoped(
                        ol,
                        nl,
                        slot,
                        event_path,
                        registry.as_deref_mut(),
                        scratch,
                    );
                    if !list_ops.is_empty() {
                        out.push(PatchOp::KeyedList {
                            slot,
                            ops: list_ops,
                        });
                    }
                }
            }
            (
                DynamicSlot::Component { inner: oi, .. },
                DynamicSlot::Component {
                    html: nh,
                    inner: ni,
                },
            ) => {
                event_path.push(EventPathSegment::Component { slot_id: slot });
                if !oi.has_same_layout(ni) {
                    let html =
                        materialize_or_inline(nh, Some(ni), event_path, registry.as_deref_mut());
                    out.push(PatchOp::ReplaceBlock { slot, html });
                } else {
                    let mut sub = Vec::new();
                    diff_blocks_into(
                        oi,
                        ni,
                        event_path,
                        registry.as_deref_mut(),
                        scratch,
                        &mut sub,
                    );
                    if is_full_sync_ops(&sub) {
                        let html = materialize_or_inline(
                            nh,
                            Some(ni),
                            event_path,
                            registry.as_deref_mut(),
                        );
                        out.push(PatchOp::ReplaceBlock { slot, html });
                    } else if !sub.is_empty() {
                        out.push(PatchOp::PatchChild { slot, ops: sub });
                    }
                }
                event_path.pop();
            }
            _ => {
                out.clear();
                out.push(PatchOp::FullSync {
                    html: new.materialize_html_at_path_opt_registry(event_path, registry),
                });
                return;
            }
        }
    }
}
