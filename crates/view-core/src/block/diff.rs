use super::keyed::diff_keyed_list_scoped;
use super::{BlockSnapshot, DiffScratch, DynamicSlot, ListKey};
use crate::render::EventScope;
use crate::wire::PatchOp;

/// 惰性事件作用域引用：仅在实际物化 HTML 或下钻嵌套容器时计算哈希，避免对无变化列表行重复哈希。
#[derive(Clone, Copy)]
pub(super) enum DiffScope<'a> {
    Resolved(EventScope),
    Keyed {
        parent: EventScope,
        slot_id: u32,
        key: &'a ListKey,
    },
}

impl DiffScope<'_> {
    #[inline]
    pub(super) fn resolve(self) -> EventScope {
        match self {
            Self::Resolved(s) => s,
            Self::Keyed {
                parent,
                slot_id,
                key,
            } => parent.enter_keyed_list_key(slot_id, key),
        }
    }
}

#[inline]
pub(super) fn is_full_sync_ops(ops: &[PatchOp]) -> bool {
    ops.len() == 1 && matches!(ops[0], PatchOp::FullSync { .. })
}

/// 对比两个 `BlockSnapshot` 产出最小 `PatchOp` 列表（仅遍历动态槽位）。
pub fn diff_blocks(
    old: &BlockSnapshot,
    new: &BlockSnapshot,
    scratch: &mut DiffScratch,
) -> Vec<PatchOp> {
    let mut ops = Vec::new();
    diff_blocks_into(
        old,
        new,
        DiffScope::Resolved(EventScope::ROOT),
        scratch,
        &mut ops,
    );
    ops
}

pub(super) fn diff_blocks_into(
    old: &BlockSnapshot,
    new: &BlockSnapshot,
    event_scope: DiffScope<'_>,
    scratch: &mut DiffScratch,
    out: &mut Vec<PatchOp>,
) {
    if old.template_id != new.template_id || old.slots.len() != new.slots.len() {
        out.clear();
        out.push(PatchOp::FullSync {
            html: new.materialize_html_in_scope(event_scope.resolve()),
        });
        return;
    }

    for (idx, (o, n)) in old.slots.iter().zip(new.slots.iter()).enumerate() {
        let slot = idx as u32;
        match (o, n) {
            (DynamicSlot::Text(ot), DynamicSlot::Text(nt)) => {
                if ot != nt {
                    out.push(PatchOp::SetText {
                        slot,
                        text: nt.clone(),
                    });
                }
            }
            (DynamicSlot::UIntText(ov), DynamicSlot::UIntText(nv)) => {
                if ov != nv {
                    out.push(PatchOp::SetText {
                        slot,
                        text: nv.to_string(),
                    });
                }
            }
            (DynamicSlot::IntText(ov), DynamicSlot::IntText(nv)) => {
                if ov != nv {
                    out.push(PatchOp::SetText {
                        slot,
                        text: nv.to_string(),
                    });
                }
            }
            (DynamicSlot::Text(ot), DynamicSlot::UIntText(nv)) => {
                let nt = nv.to_string();
                if ot != &nt {
                    out.push(PatchOp::SetText { slot, text: nt });
                }
            }
            (DynamicSlot::UIntText(ov), DynamicSlot::Text(nt)) => {
                if ov.to_string() != *nt {
                    out.push(PatchOp::SetText {
                        slot,
                        text: nt.clone(),
                    });
                }
            }
            (DynamicSlot::Text(ot), DynamicSlot::IntText(nv)) => {
                let nt = nv.to_string();
                if ot != &nt {
                    out.push(PatchOp::SetText { slot, text: nt });
                }
            }
            (DynamicSlot::IntText(ov), DynamicSlot::Text(nt)) => {
                if ov.to_string() != *nt {
                    out.push(PatchOp::SetText {
                        slot,
                        text: nt.clone(),
                    });
                }
            }
            (DynamicSlot::RawHtml(oh), DynamicSlot::RawHtml(nh)) => {
                if oh != nh {
                    out.clear();
                    out.push(PatchOp::FullSync {
                        html: new.materialize_html_in_scope(event_scope.resolve()),
                    });
                    return;
                }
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
                let branch_scope = event_scope.resolve().enter_branch(slot, *nb);
                if ob != nb {
                    let html = if !nh.is_empty() {
                        nh.clone()
                    } else if let Some(ns) = ni {
                        ns.materialize_html_in_scope(branch_scope)
                    } else {
                        String::new()
                    };
                    out.push(PatchOp::ReplaceBlock { slot, html });
                } else if let (Some(os), Some(ns)) = (oi, ni) {
                    let mut sub = Vec::new();
                    diff_blocks_into(os, ns, DiffScope::Resolved(branch_scope), scratch, &mut sub);
                    if is_full_sync_ops(&sub) {
                        let html = if !nh.is_empty() {
                            nh.clone()
                        } else {
                            ns.materialize_html_in_scope(branch_scope)
                        };
                        out.push(PatchOp::ReplaceBlock { slot, html });
                    } else if !sub.is_empty() {
                        out.push(PatchOp::PatchChild { slot, ops: sub });
                    }
                }
            }
            (DynamicSlot::KeyedList(ol), DynamicSlot::KeyedList(nl)) => {
                let list_ops = diff_keyed_list_scoped(ol, nl, slot, event_scope.resolve(), scratch);
                if !list_ops.is_empty() {
                    out.push(PatchOp::KeyedList {
                        slot,
                        ops: list_ops,
                    });
                }
            }
            (
                DynamicSlot::Component { inner: oi, .. },
                DynamicSlot::Component {
                    html: nh,
                    inner: ni,
                },
            ) => {
                let comp_scope = event_scope.resolve().enter_component(slot);
                if oi.template_id != ni.template_id {
                    let html = if !nh.is_empty() {
                        nh.clone()
                    } else {
                        ni.materialize_html_in_scope(comp_scope)
                    };
                    out.push(PatchOp::ReplaceBlock { slot, html });
                } else {
                    let mut sub = Vec::new();
                    diff_blocks_into(oi, ni, DiffScope::Resolved(comp_scope), scratch, &mut sub);
                    if is_full_sync_ops(&sub) {
                        let html = if !nh.is_empty() {
                            nh.clone()
                        } else {
                            ni.materialize_html_in_scope(comp_scope)
                        };
                        out.push(PatchOp::ReplaceBlock { slot, html });
                    } else if !sub.is_empty() {
                        out.push(PatchOp::PatchChild { slot, ops: sub });
                    }
                }
            }
            _ => {
                out.clear();
                out.push(PatchOp::FullSync {
                    html: new.materialize_html_in_scope(event_scope.resolve()),
                });
                return;
            }
        }
    }
}
