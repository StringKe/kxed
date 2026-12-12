use super::diff::{diff_blocks_into, is_full_sync_ops};
use super::slot::write_list_key_anchor;
use super::{DiffScratch, KeyedItemSnapshot, ListKey};
use crate::render::{EventPathSegment, EventRegistry};
use crate::wire::KeyedPatchOp;
use crate::HtmlBuffer;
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

pub(super) fn diff_keyed_list_scoped(
    old: &[KeyedItemSnapshot],
    new: &[KeyedItemSnapshot],
    list_slot_id: u32,
    event_path: &mut SmallVec<[EventPathSegment; 4]>,
    mut registry: Option<&mut EventRegistry>,
    scratch: &mut DiffScratch,
) -> Vec<KeyedPatchOp> {
    let mut ops = Vec::new();
    let mut i = 0usize;
    let l2 = new.len();
    let mut e1 = old.len() as isize - 1;
    let mut e2 = l2 as isize - 1;

    // 1. 头部同 key 同步
    while i as isize <= e1 && i as isize <= e2 {
        let o = &old[i];
        let n = &new[i];
        if o.key == n.key {
            patch_keyed_item(
                o,
                n,
                list_slot_id,
                event_path,
                registry.as_deref_mut(),
                scratch,
                &mut ops,
            );
            i += 1;
        } else {
            break;
        }
    }

    // 2. 尾部同 key 同步
    while i as isize <= e1 && i as isize <= e2 {
        let o = &old[e1 as usize];
        let n = &new[e2 as usize];
        if o.key == n.key {
            patch_keyed_item(
                o,
                n,
                list_slot_id,
                event_path,
                registry.as_deref_mut(),
                scratch,
                &mut ops,
            );
            e1 -= 1;
            e2 -= 1;
        } else {
            break;
        }
    }

    // 3. 仅剩新增节点
    if i as isize > e1 {
        if i as isize <= e2 {
            let anchor = new.get((e2 + 1) as usize).map(|it| it.key.clone());
            for n in &new[i..=e2 as usize] {
                event_path.push(EventPathSegment::Keyed {
                    slot_id: list_slot_id,
                    key: n.key.clone(),
                });
                let html = n.resolve_html_at_path_opt_registry(event_path, registry.as_deref_mut());
                event_path.pop();
                ops.push(KeyedPatchOp::InsertBefore {
                    before_key: anchor.clone(),
                    key: n.key.clone(),
                    html,
                });
            }
        }
        return ops;
    }

    // 4. 仅剩删除节点
    if i as isize > e2 {
        for o in &old[i..=e1 as usize] {
            ops.push(KeyedPatchOp::Remove { key: o.key.clone() });
        }
        return ops;
    }

    // 5. 乱序未知区间：先用局部 map（避免递归 diff 子项时污染 scratch）
    let s1 = i;
    let s2 = i;
    let to_be_patched = (e2 as usize) - s2 + 1;

    let mut key_to_new: HashMap<&ListKey, usize> = HashMap::with_capacity(to_be_patched);
    for (idx, item) in new.iter().enumerate().take(e2 as usize + 1).skip(s2) {
        key_to_new.insert(&item.key, idx);
    }

    let mut new_to_old = vec![0usize; to_be_patched];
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
            patch_keyed_item(
                o,
                &new[new_idx],
                list_slot_id,
                event_path,
                registry.as_deref_mut(),
                scratch,
                &mut ops,
            );
        } else {
            ops.push(KeyedPatchOp::Remove { key: o.key.clone() });
        }
    }

    let increasing_seq = if moved {
        lis_into(
            &new_to_old,
            &mut scratch.lis_predecessors,
            &mut scratch.lis_result,
        );
        scratch.lis_result.clone()
    } else {
        Vec::new()
    };
    let mut j = increasing_seq.len() as isize - 1;

    for rel in (0..to_be_patched).rev() {
        let next_idx = s2 + rel;
        let anchor = new.get(next_idx + 1).map(|it| it.key.clone());
        if new_to_old[rel] == 0 {
            let item = &new[next_idx];
            event_path.push(EventPathSegment::Keyed {
                slot_id: list_slot_id,
                key: item.key.clone(),
            });
            let html = item.resolve_html_at_path_opt_registry(event_path, registry.as_deref_mut());
            event_path.pop();
            ops.push(KeyedPatchOp::InsertBefore {
                before_key: anchor,
                key: item.key.clone(),
                html,
            });
        } else if moved {
            if j < 0 || rel != increasing_seq[j as usize] {
                ops.push(KeyedPatchOp::MoveBefore {
                    before_key: anchor,
                    key: new[next_idx].key.clone(),
                });
            } else {
                j -= 1;
            }
        }
    }

    ops
}

#[inline]
fn patch_keyed_item(
    old: &KeyedItemSnapshot,
    new: &KeyedItemSnapshot,
    list_slot_id: u32,
    event_path: &mut SmallVec<[EventPathSegment; 4]>,
    mut registry: Option<&mut EventRegistry>,
    scratch: &mut DiffScratch,
    ops: &mut Vec<KeyedPatchOp>,
) {
    if !old.snapshot.has_same_layout(&new.snapshot) {
        event_path.push(EventPathSegment::Keyed {
            slot_id: list_slot_id,
            key: new.key.clone(),
        });
        let html = new.resolve_html_at_path_opt_registry(event_path, registry);
        event_path.pop();
        ops.push(KeyedPatchOp::Replace {
            key: new.key.clone(),
            html,
        });
    } else if old.snapshot.slots != new.snapshot.slots {
        event_path.push(EventPathSegment::Keyed {
            slot_id: list_slot_id,
            key: new.key.clone(),
        });
        let mut sub = Vec::new();
        diff_blocks_into(
            &old.snapshot,
            &new.snapshot,
            event_path,
            registry.as_deref_mut(),
            scratch,
            &mut sub,
        );
        if is_full_sync_ops(&sub) {
            let html = new.resolve_html_at_path_opt_registry(event_path, registry);
            event_path.pop();
            ops.push(KeyedPatchOp::Replace {
                key: new.key.clone(),
                html,
            });
        } else {
            event_path.pop();
            if !sub.is_empty() {
                ops.push(KeyedPatchOp::Patch {
                    key: new.key.clone(),
                    ops: sub,
                });
            }
        }
    }
}
