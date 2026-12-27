//! 服务端零依赖自动增量 Diff：对齐 `KxedViewPatcher` 槽位水合语义，支持纯文本 `SetText`、`data-kx-s` 属性差分与顶层块 `ReplaceBlock`。

use super::attrs::diff_tag_attributes;
use super::html::html_unescape;
use super::scan::{ScanEvent, ScanState, next_scan_event};
use crate::PatchOp;
use std::collections::HashMap;

#[inline]
fn has_auto_slot_marker(html: &str) -> bool {
    const SLOT_ATTR: &[u8] = b"data-kx-s";
    html.contains("<!--kx:")
        || html
            .as_bytes()
            .windows(SLOT_ATTR.len())
            .any(|w| w.eq_ignore_ascii_case(SLOT_ATTR))
}

/// 统计 HTML 中可安全自动增量更新的槽位与块总数（含文本槽位、`data-kx-s` 元素槽位与顶层块）。
pub(in crate::runtime) fn count_auto_slots(html: &str) -> u32 {
    if !has_auto_slot_marker(html) {
        return 0;
    }
    let mut pos = 0;
    let mut state = ScanState::default();
    let mut count = 0u32;
    loop {
        match next_scan_event(html, pos, &mut state) {
            ScanEvent::TextSlot {
                next_pos,
                in_template,
                ..
            }
            | ScanEvent::ElementSlot {
                next_pos,
                in_template,
                ..
            } => {
                if !in_template {
                    count = count.saturating_add(1);
                }
                pos = next_pos;
            }
            ScanEvent::Block {
                block_id,
                next_pos,
                in_template,
                ..
            } => {
                if block_id.is_some() && !in_template {
                    count = count.saturating_add(1);
                }
                pos = next_pos;
            }
            ScanEvent::EmbeddedSubtree { next_pos, .. } => {
                pos = next_pos;
            }
            ScanEvent::End => return count,
            ScanEvent::Abort => return 0,
        }
    }
}

/// 为未实现 `snapshot()` 的组件生成首屏 `HydrateManifest`（仅当存在可增量槽位时返回 `Some`）。
pub(in crate::runtime) fn auto_hydrate_manifest(html: &str) -> Option<crate::HydrateManifest> {
    let slot_count = count_auto_slots(html);
    (slot_count > 0).then_some(crate::HydrateManifest {
        version: 1,
        seq: 0,
        root_template: kxed_view::WireTemplateId(0),
        slot_count,
        templates: Vec::new(),
    })
}

const INLINE_SLOT_LIMIT: usize = 64;

/// 轻量槽位出现次数计数器：小序号走栈上定长数组零分配，仅在序号超出内联阈值时惰性创建 `HashMap`。
struct SlotCounter {
    inline: [u8; INLINE_SLOT_LIMIT],
    overflow: Option<HashMap<u32, u8>>,
}

impl SlotCounter {
    #[inline]
    fn new() -> Self {
        Self {
            inline: [0; INLINE_SLOT_LIMIT],
            overflow: None,
        }
    }

    #[inline]
    fn record(&mut self, id: u32) {
        let idx = id as usize;
        if idx < INLINE_SLOT_LIMIT {
            self.inline[idx] = self.inline[idx].saturating_add(1);
        } else {
            let entry = self
                .overflow
                .get_or_insert_with(HashMap::new)
                .entry(id)
                .or_insert(0);
            *entry = entry.saturating_add(1);
        }
    }

    #[inline]
    fn is_unique(&self, id: u32) -> bool {
        let idx = id as usize;
        if idx < INLINE_SLOT_LIMIT {
            self.inline[idx] == 1
        } else {
            self.overflow
                .as_ref()
                .and_then(|map| map.get(&id))
                .copied()
                .unwrap_or(0)
                == 1
        }
    }
}

/// 零依赖 O(N) 服务端自动增量 Diff：支持 `SetText`、`data-kx-s` 属性变更（`SetAttr`/`RemoveAttr`/`SetBoolProp`）与顶层块 `ReplaceBlock`；
/// 任何结构变更、槽位冲突或 `<template>` 内变化均平滑返回 `None` 回退 `Effect::Morph`。
pub(in crate::runtime) fn diff_auto_slots(old_html: &str, new_html: &str) -> Option<Vec<PatchOp>> {
    if !has_auto_slot_marker(old_html) {
        return None;
    }
    let mut old_pos = 0usize;
    let mut new_pos = 0usize;
    let mut old_state = ScanState::default();
    let mut new_state = ScanState::default();
    let mut patchable_slots = 0u32;
    let mut slot_counts = SlotCounter::new();
    let mut block_counts = SlotCounter::new();
    let mut ops = Vec::new();

    loop {
        let old_ev = next_scan_event(old_html, old_pos, &mut old_state);
        match old_ev {
            ScanEvent::Abort => return None,
            ScanEvent::End if patchable_slots == 0 => return None,
            _ => {}
        }
        let new_ev = next_scan_event(new_html, new_pos, &mut new_state);
        match (old_ev, new_ev) {
            (
                ScanEvent::TextSlot {
                    static_end: o_end,
                    slot_id: o_id,
                    content: o_text,
                    next_pos: o_next,
                    ..
                },
                ScanEvent::TextSlot {
                    static_end: n_end,
                    slot_id: n_id,
                    content: n_text,
                    next_pos: n_next,
                    in_template,
                },
            ) => {
                if o_id != n_id || old_html[old_pos..o_end] != new_html[new_pos..n_end] {
                    return None;
                }
                slot_counts.record(n_id);
                if !in_template {
                    patchable_slots = patchable_slots.saturating_add(1);
                }
                if o_text != n_text {
                    if in_template {
                        return None;
                    }
                    let text = html_unescape(n_text)?;
                    ops.push(PatchOp::SetText { slot: n_id, text });
                }
                old_pos = o_next;
                new_pos = n_next;
            }
            (
                ScanEvent::EmbeddedSubtree {
                    static_end: o_end,
                    slot_id: o_id,
                    raw_span: o_span,
                    next_pos: o_next,
                },
                ScanEvent::EmbeddedSubtree {
                    static_end: n_end,
                    slot_id: n_id,
                    raw_span: n_span,
                    next_pos: n_next,
                },
            ) => {
                if o_id != n_id
                    || old_html[old_pos..o_end] != new_html[new_pos..n_end]
                    || o_span != n_span
                {
                    return None;
                }
                slot_counts.record(n_id);
                old_pos = o_next;
                new_pos = n_next;
            }
            (
                ScanEvent::ElementSlot {
                    static_end: o_end,
                    slot_ids: o_ids,
                    tag_open: o_tag,
                    next_pos: o_next,
                    ..
                },
                ScanEvent::ElementSlot {
                    static_end: n_end,
                    slot_ids: n_ids,
                    tag_open: n_tag,
                    next_pos: n_next,
                    in_template,
                },
            ) => {
                if o_ids != n_ids || old_html[old_pos..o_end] != new_html[new_pos..n_end] {
                    return None;
                }
                for &id in &n_ids {
                    slot_counts.record(id);
                }
                if !in_template {
                    patchable_slots = patchable_slots.saturating_add(1);
                }
                if o_tag != n_tag {
                    if in_template {
                        return None;
                    }
                    let primary_slot = *n_ids.first()?;
                    if !diff_tag_attributes(primary_slot, o_tag, n_tag, &mut ops) {
                        return None;
                    }
                }
                old_pos = o_next;
                new_pos = n_next;
            }
            (
                ScanEvent::Block {
                    static_end: o_end,
                    raw_id: o_raw,
                    inner: o_inner,
                    next_pos: o_next,
                    ..
                },
                ScanEvent::Block {
                    static_end: n_end,
                    block_id: n_bid,
                    raw_id: n_raw,
                    inner: n_inner,
                    next_pos: n_next,
                    in_template,
                    in_svg,
                },
            ) => {
                if o_raw != n_raw || old_html[old_pos..o_end] != new_html[new_pos..n_end] {
                    return None;
                }
                if let Some(bid) = n_bid {
                    block_counts.record(bid);
                    if !in_template {
                        patchable_slots = patchable_slots.saturating_add(1);
                    }
                }
                if o_inner != n_inner {
                    let bid = n_bid?;
                    if in_template || in_svg {
                        return None;
                    }
                    ops.push(PatchOp::ReplaceBlock {
                        slot: bid,
                        html: n_inner.to_owned(),
                    });
                }
                old_pos = o_next;
                new_pos = n_next;
            }
            (ScanEvent::End, ScanEvent::End) => {
                if patchable_slots == 0 || old_html[old_pos..] != new_html[new_pos..] {
                    return None;
                }
                for op in &ops {
                    match op {
                        PatchOp::SetText { slot, .. }
                        | PatchOp::SetAttr { slot, .. }
                        | PatchOp::RemoveAttr { slot, .. }
                        | PatchOp::SetBoolProp { slot, .. } => {
                            if !slot_counts.is_unique(*slot) {
                                return None;
                            }
                        }
                        PatchOp::ReplaceBlock { slot, .. } => {
                            if !block_counts.is_unique(*slot) {
                                return None;
                            }
                        }
                        _ => return None,
                    }
                }
                return Some(ops);
            }
            _ => return None,
        }
    }
}
