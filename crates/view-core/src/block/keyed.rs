use super::diff::{diff_blocks_into, is_full_sync_ops};
use super::slot::write_list_key_anchor;
use super::{DiffScratch, DynamicSlot, KeyedItemSnapshot, ListKey};
use crate::HtmlBuffer;
use crate::render::{EventPathSegment, EventRegistry};
use crate::wire::{KeyedPatchOp, PatchOp};
use smallvec::SmallVec;
use std::collections::HashMap;

pub(super) const MAX_WIRE_KEY_BYTES: usize = 256;

pub(super) fn has_oversized_wire_key(old: &[KeyedItemSnapshot], new: &[KeyedItemSnapshot]) -> bool {
    old.iter()
        .chain(new.iter())
        .any(|item| matches!(&item.key, ListKey::Str(s) if s.len() > MAX_WIRE_KEY_BYTES))
}

pub(super) fn materialize_keyed_list_inner_html(
    items: &[KeyedItemSnapshot],
    slot_id: u32,
    event_path: &mut SmallVec<[EventPathSegment; 4]>,
    mut registry: Option<&mut EventRegistry>,
) -> String {
    let mut buf = HtmlBuffer::new();
    for item in items {
        buf.push_static("<!--kx:k:");
        write_list_key_anchor(&item.key, &mut buf);
        buf.push_static("-->");
        if !item.html.is_empty() {
            buf.push_raw(&item.html);
        } else {
            event_path.push(EventPathSegment::Keyed {
                slot_id,
                key: item.key.clone(),
            });
            let mut rcdata_depth = 0u16;
            item.snapshot.write_materialized_with_ctx(
                &mut buf,
                &mut rcdata_depth,
                event_path,
                registry.as_deref_mut(),
            );
            event_path.pop();
        }
        buf.push_static("<!--/kx:k:");
        write_list_key_anchor(&item.key, &mut buf);
        buf.push_static("-->");
    }
    buf.into_string()
}

/// O(k log k) 最长递增子序列（跳过 0），返回严格递增的输入下标序列（与 Vue 3 `getSequence` 一致）。
pub fn longest_increasing_subsequence(arr: &[usize]) -> Vec<usize> {
    let mut p = vec![0usize; arr.len()];
    let mut result = Vec::new();
    lis_into(arr, &mut p, &mut result);
    result
}

fn lis_into(arr: &[usize], p: &mut Vec<usize>, result: &mut Vec<usize>) {
    p.clear();
    p.resize(arr.len(), 0);
    result.clear();

    for (i, &arr_i) in arr.iter().enumerate() {
        if arr_i == 0 {
            continue;
        }
        if let Some(&last_idx) = result.last() {
            if arr[last_idx] < arr_i {
                p[i] = last_idx;
                result.push(i);
                continue;
            }
        } else {
            result.push(i);
            continue;
        }
        let mut lo = 0usize;
        let mut hi = result.len() - 1;
        while lo < hi {
            let mid = (lo + hi) >> 1;
            if arr[result[mid]] < arr_i {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        if arr_i < arr[result[lo]] {
            if lo > 0 {
                p[i] = result[lo - 1];
            }
            result[lo] = i;
        }
    }

    let mut u = result.len();
    if u == 0 {
        return;
    }
    let mut v = result[u - 1];
    while u > 0 {
        u -= 1;
        result[u] = v;
        v = p[v];
    }
}

/// Vue 3 五步法 Keyed Diff（头尾双指针 + 哈希 + `moved` 剪枝 + O(k log k) LIS 最小移动）。
pub fn diff_keyed_list(
    old: &[KeyedItemSnapshot],
    new: &[KeyedItemSnapshot],
    scratch: &mut DiffScratch,
) -> Vec<KeyedPatchOp> {
    let mut event_path = SmallVec::new();
    diff_keyed_list_scoped(old, new, 0, &mut event_path, None, scratch)
}

struct KeyedDiffCtx<'a> {
    slot_id: u32,
    event_path: &'a mut SmallVec<[EventPathSegment; 4]>,
    registry: Option<&'a mut EventRegistry>,
    scratch: &'a mut DiffScratch,
    ops: Vec<KeyedPatchOp>,
}

impl KeyedDiffCtx<'_> {
    #[inline]
    fn insert_before(&mut self, item: &KeyedItemSnapshot, before_key: Option<ListKey>) {
        self.event_path.push(EventPathSegment::Keyed {
            slot_id: self.slot_id,
            key: item.key.clone(),
        });
        let html =
            item.resolve_html_at_path_opt_registry(self.event_path, self.registry.as_deref_mut());
        self.event_path.pop();
        self.ops.push(KeyedPatchOp::InsertBefore {
            before_key,
            key: item.key.clone(),
            html,
        });
    }

    #[inline]
    fn patch_item(&mut self, old: &KeyedItemSnapshot, new: &KeyedItemSnapshot) {
        if !old.snapshot.has_same_layout(&new.snapshot) {
            self.event_path.push(EventPathSegment::Keyed {
                slot_id: self.slot_id,
                key: new.key.clone(),
            });
            let html = new
                .resolve_html_at_path_opt_registry(self.event_path, self.registry.as_deref_mut());
            self.event_path.pop();
            self.ops.push(KeyedPatchOp::Replace {
                key: new.key.clone(),
                html,
            });
            return;
        }

        let push_event_path = !matches!(new.key, ListKey::Str(_))
            || needs_event_path_for_diff(&old.snapshot.slots, &new.snapshot.slots);
        if push_event_path {
            self.event_path.push(EventPathSegment::Keyed {
                slot_id: self.slot_id,
                key: new.key.clone(),
            });
        }

        let mut sub = Vec::new();
        diff_blocks_into(
            &old.snapshot,
            &new.snapshot,
            self.event_path,
            self.registry.as_deref_mut(),
            self.scratch,
            &mut sub,
        );
        if push_event_path {
            self.event_path.pop();
        }

        if is_full_sync_ops(&sub) {
            let html = if !new.html.is_empty() {
                new.html.clone()
            } else if let Some(PatchOp::FullSync { html }) = sub.pop() {
                html
            } else {
                unreachable!()
            };
            self.ops.push(KeyedPatchOp::Replace {
                key: new.key.clone(),
                html,
            });
        } else if !sub.is_empty() {
            self.ops.push(KeyedPatchOp::Patch {
                key: new.key.clone(),
                ops: sub,
            });
        }
    }
}

pub(super) fn diff_keyed_list_scoped(
    old: &[KeyedItemSnapshot],
    new: &[KeyedItemSnapshot],
    list_slot_id: u32,
    event_path: &mut SmallVec<[EventPathSegment; 4]>,
    registry: Option<&mut EventRegistry>,
    scratch: &mut DiffScratch,
) -> Vec<KeyedPatchOp> {
    let mut ctx = KeyedDiffCtx {
        slot_id: list_slot_id,
        event_path,
        registry,
        scratch,
        ops: Vec::new(),
    };
    let mut i = 0usize;
    let mut e1 = old.len() as isize - 1;
    let mut e2 = new.len() as isize - 1;

    // 1. 头部同 key 同步
    while i as isize <= e1 && i as isize <= e2 && old[i].key == new[i].key {
        ctx.patch_item(&old[i], &new[i]);
        i += 1;
    }

    // 2. 尾部同 key 同步
    while i as isize <= e1 && i as isize <= e2 && old[e1 as usize].key == new[e2 as usize].key {
        ctx.patch_item(&old[e1 as usize], &new[e2 as usize]);
        e1 -= 1;
        e2 -= 1;
    }

    // 3. 仅剩新增节点
    if i as isize > e1 {
        if i as isize <= e2 {
            let anchor = new.get((e2 + 1) as usize).map(|it| it.key.clone());
            for n in &new[i..=e2 as usize] {
                ctx.insert_before(n, anchor.clone());
            }
        }
        return ctx.ops;
    }

    // 4. 仅剩删除节点
    if i as isize > e2 {
        for o in &old[i..=e1 as usize] {
            ctx.ops.push(KeyedPatchOp::Remove { key: o.key.clone() });
        }
        return ctx.ops;
    }

    // 5. 乱序未知区间：先用局部 map（避免递归 diff 子项时污染 scratch）
    let s1 = i;
    let s2 = i;
    let to_be_patched = (e2 as usize) - s2 + 1;

    let mut key_to_new: HashMap<&ListKey, usize> = HashMap::with_capacity(to_be_patched);
    for (idx, item) in new.iter().enumerate().take(e2 as usize + 1).skip(s2) {
        key_to_new.insert(&item.key, idx);
    }

    let mut new_to_old = std::mem::take(&mut ctx.scratch.new_to_old);
    new_to_old.clear();
    new_to_old.resize(to_be_patched, 0);
    let mut moved = false;
    let mut max_new_index_so_far = 0usize;

    for (old_idx, o) in old.iter().enumerate().take(e1 as usize + 1).skip(s1) {
        if let Some(&new_idx) = key_to_new.get(&o.key) {
            new_to_old[new_idx - s2] = old_idx + 1;
            if new_idx >= max_new_index_so_far {
                max_new_index_so_far = new_idx;
            } else {
                moved = true;
            }
            ctx.patch_item(o, &new[new_idx]);
        } else {
            ctx.ops.push(KeyedPatchOp::Remove { key: o.key.clone() });
        }
    }

    if moved {
        lis_into(
            &new_to_old,
            &mut ctx.scratch.lis_predecessors,
            &mut ctx.scratch.lis_result,
        );
    }
    let mut j = if moved {
        ctx.scratch.lis_result.len() as isize - 1
    } else {
        -1
    };

    for rel in (0..to_be_patched).rev() {
        let next_idx = s2 + rel;
        if new_to_old[rel] == 0 {
            let anchor = new.get(next_idx + 1).map(|it| it.key.clone());
            ctx.insert_before(&new[next_idx], anchor);
        } else if moved {
            if j < 0 || rel != ctx.scratch.lis_result[j as usize] {
                let anchor = new.get(next_idx + 1).map(|it| it.key.clone());
                ctx.ops.push(KeyedPatchOp::MoveBefore {
                    before_key: anchor,
                    key: new[next_idx].key.clone(),
                });
            } else {
                j -= 1;
            }
        }
    }

    if new_to_old.capacity() >= ctx.scratch.new_to_old.capacity() {
        ctx.scratch.new_to_old = new_to_old;
    }

    ctx.ops
}

#[inline]
fn needs_event_path_for_diff(old: &[DynamicSlot], new: &[DynamicSlot]) -> bool {
    use DynamicSlot::*;
    old.len() != new.len()
        || old.iter().zip(new.iter()).any(|pair| {
            !matches!(
                pair,
                (
                    Text(_) | UIntText(_) | IntText(_),
                    Text(_) | UIntText(_) | IntText(_)
                ) | (Attr { .. }, Attr { .. })
                    | (AttrUInt { .. }, AttrUInt { .. })
                    | (AttrInt { .. }, AttrInt { .. })
                    | (BoolAttr { .. }, BoolAttr { .. })
                    | (Spread(_), Spread(_))
            )
        })
}
