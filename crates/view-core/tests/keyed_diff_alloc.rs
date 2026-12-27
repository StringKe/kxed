use kxed_view_core::block::{
    BlockSnapshot, DiffScratch, DynamicSlot, KeyedItemSnapshot, ListKey, SnapshotRenderOp,
    WireTemplateId, diff_keyed_list,
};
use kxed_view_core::wire::{KeyedPatchOp, PatchOp};
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::hint::black_box;

struct CountingAlloc;

thread_local! {
    static TRACKING: Cell<bool> = const { Cell::new(false) };
    static ALLOC_CALLS: Cell<usize> = const { Cell::new(0) };
}

#[global_allocator]
static GLOBAL: CountingAlloc = CountingAlloc;

#[allow(unsafe_code)]
unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        TRACKING.with(|tracking| {
            if tracking.get() {
                ALLOC_CALLS.with(|calls| calls.set(calls.get() + 1));
            }
        });
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        TRACKING.with(|tracking| {
            if tracking.get() {
                ALLOC_CALLS.with(|calls| calls.set(calls.get() + 1));
            }
        });
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

fn measure_allocs<R>(f: impl FnOnce() -> R) -> (usize, R) {
    ALLOC_CALLS.with(|calls| calls.set(0));
    TRACKING.with(|tracking| tracking.set(true));
    let res = f();
    TRACKING.with(|tracking| tracking.set(false));
    (ALLOC_CALLS.with(Cell::get), res)
}

fn make_flat_row(key: ListKey, idx: usize, version: usize) -> KeyedItemSnapshot {
    let mut snap = BlockSnapshot::new(WireTemplateId(10));
    snap.push_slot(DynamicSlot::Text(format!(
        "title-item-{idx}-static-prefix-0123456789"
    )));
    snap.push_slot(DynamicSlot::Text(format!(
        "subtitle-item-{idx}-static-prefix-0123456789"
    )));
    snap.push_slot(DynamicSlot::attr(
        "class",
        Some("row-item-selected-state".into()),
    ));
    snap.push_slot(DynamicSlot::Text(format!("val-{idx}-{version}")));
    KeyedItemSnapshot {
        key,
        html: String::new(),
        snapshot: snap,
    }
}

fn make_nested_tree(
    depth: usize,
    fanout: usize,
    leaf_count: usize,
    mutate_last: bool,
) -> Vec<KeyedItemSnapshot> {
    if depth == 0 {
        return (0..leaf_count)
            .map(|i| {
                let mut snap = BlockSnapshot::new(WireTemplateId(20));
                let ver = if mutate_last && i + 1 == leaf_count {
                    1
                } else {
                    0
                };
                snap.push_slot(DynamicSlot::Text(format!(
                    "leaf-payload-long-string-{i}-v{ver}"
                )));
                KeyedItemSnapshot {
                    key: ListKey::from(i as u64),
                    html: String::new(),
                    snapshot: snap,
                }
            })
            .collect();
    }
    (0..fanout)
        .map(|i| {
            let mut snap = BlockSnapshot::new(WireTemplateId(20 + depth as u32));
            let child_mutate = mutate_last && i + 1 == fanout;
            snap.push_slot(DynamicSlot::KeyedList(make_nested_tree(
                depth - 1,
                fanout,
                leaf_count,
                child_mutate,
            )));
            KeyedItemSnapshot {
                key: ListKey::from(i as u64),
                html: String::new(),
                snapshot: snap,
            }
        })
        .collect()
}

#[test]
fn keyed_diff_avoids_redundant_allocations_on_string_keys_and_lis() {
    let mut scratch = DiffScratch::new();
    let n = 1_000usize;

    let flat_old: Vec<_> = (0..n)
        .map(|i| make_flat_row(ListKey::from(format!("row-key-{i:04}")), i, 0))
        .collect();
    let flat_same = flat_old.clone();

    // 1. 全量未变更字符串键列表 diff 保持 0 分配
    let (allocs_same, ops_same) =
        measure_allocs(|| black_box(diff_keyed_list(&flat_old, &flat_same, &mut scratch)));
    assert!(ops_same.is_empty());
    assert_eq!(
        allocs_same, 0,
        "unchanged string-keyed list diff should not allocate"
    );

    // 2. 全量变更扁平字符串键列表：叶子槽不额外克隆 EventPathSegment::Keyed（应 <= 3020，优化前 4009）
    let flat_all: Vec<_> = (0..n)
        .map(|i| make_flat_row(ListKey::from(format!("row-key-{i:04}")), i, 1))
        .collect();
    let (allocs_all, ops_all) =
        measure_allocs(|| black_box(diff_keyed_list(&flat_old, &flat_all, &mut scratch)));
    assert_eq!(ops_all.len(), n);
    assert!(
        allocs_all <= 3_020,
        "leaf-only string-keyed patch allocated {allocs_all} times (expected <= 3020)"
    );

    // 3. 尾项置顶（999 项命中 LIS）：复用 scratch.new_to_old、不克隆 lis_result、不为 LIS 项克隆 anchor
    let mut reordered = flat_old.clone();
    let last = reordered.pop().unwrap();
    reordered.insert(0, last);
    let _ = diff_keyed_list(&flat_old, &reordered, &mut scratch);
    let (allocs_reorder, ops_reorder) =
        measure_allocs(|| black_box(diff_keyed_list(&flat_old, &reordered, &mut scratch)));
    assert_eq!(ops_reorder.len(), 1);
    assert!(matches!(ops_reorder[0], KeyedPatchOp::MoveBefore { .. }));
    assert!(
        allocs_reorder <= 8,
        "reordered LIS diff allocated {allocs_reorder} times (expected <= 8, was 1004)"
    );
}

#[test]
fn keyed_diff_nested_and_full_sync_replace_semantics_preserved() {
    let mut scratch = DiffScratch::new();

    // 1. 深层嵌套 KeyedList 仅单叶变化时精准下钻产出单条 Patch 链
    let nested_old = make_nested_tree(5, 2, 8, false);
    let nested_new = make_nested_tree(5, 2, 8, true);
    let ops = diff_keyed_list(&nested_old, &nested_new, &mut scratch);
    assert_eq!(ops.len(), 1);
    assert!(matches!(
        &ops[0],
        KeyedPatchOp::Patch {
            key: ListKey::UInt(1),
            ..
        }
    ));

    // 2. 同模板但 RawHtml 变化触发 FullSync -> Replace，复用物化 HTML
    static STATICS: &[&str] = &["<li>", "</li>"];
    static RENDER_OPS: &[SnapshotRenderOp] = &[
        SnapshotRenderOp::Static(0),
        SnapshotRenderOp::Slot {
            slot_id: 0,
            emit_anchors: false,
        },
        SnapshotRenderOp::Static(1),
    ];
    let mut old_snap = BlockSnapshot::with_layout(WireTemplateId(99), 1, STATICS, RENDER_OPS);
    old_snap.push_slot(DynamicSlot::RawHtml("<b>old</b>".into()));
    let mut new_snap = BlockSnapshot::with_layout(WireTemplateId(99), 1, STATICS, RENDER_OPS);
    new_snap.push_slot(DynamicSlot::RawHtml("<i>new</i>".into()));

    let old_list = vec![KeyedItemSnapshot {
        key: ListKey::from("k1"),
        html: String::new(),
        snapshot: old_snap,
    }];
    let new_list = vec![KeyedItemSnapshot {
        key: ListKey::from("k1"),
        html: String::new(),
        snapshot: new_snap,
    }];
    let replace_ops = diff_keyed_list(&old_list, &new_list, &mut scratch);
    assert_eq!(
        replace_ops,
        vec![KeyedPatchOp::Replace {
            key: ListKey::from("k1"),
            html: "<li><i>new</i></li>".into(),
        }]
    );

    // 3. 递归嵌套 KeyedList 同时触发乱序区间时，scratch.new_to_old 互不污染
    let make_inner = |keys: &[u64]| -> DynamicSlot {
        DynamicSlot::KeyedList(
            keys.iter()
                .map(|&k| {
                    let mut s = BlockSnapshot::new(WireTemplateId(30));
                    s.push_slot(DynamicSlot::UIntText(k));
                    KeyedItemSnapshot {
                        key: ListKey::from(k),
                        html: format!("<span>{k}</span>"),
                        snapshot: s,
                    }
                })
                .collect(),
        )
    };
    let make_outer = |order: &[(u64, &[u64])]| -> Vec<KeyedItemSnapshot> {
        order
            .iter()
            .map(|&(k, inner)| {
                let mut s = BlockSnapshot::new(WireTemplateId(31));
                s.push_slot(make_inner(inner));
                KeyedItemSnapshot {
                    key: ListKey::from(k),
                    html: String::new(),
                    snapshot: s,
                }
            })
            .collect()
    };
    let outer_old = make_outer(&[(1, &[10, 20, 30]), (2, &[1, 2, 3]), (3, &[7, 8, 9])]);
    let outer_new = make_outer(&[(3, &[9, 7, 8]), (1, &[30, 10, 20]), (2, &[2, 3, 1])]);
    let nested_reorder_ops = diff_keyed_list(&outer_old, &outer_new, &mut scratch);
    assert!(
        nested_reorder_ops
            .iter()
            .any(|op| matches!(op, KeyedPatchOp::MoveBefore { .. }))
    );
    assert!(nested_reorder_ops.iter().any(|op| {
        matches!(
            op,
            KeyedPatchOp::Patch { ops, .. }
                if ops.iter().any(|p| matches!(p, PatchOp::KeyedList { .. }))
        )
    }));
}
