use kxed_view_core::assets::AssetCollector;
use kxed_view_core::block::{
    diff_blocks, diff_keyed_list, longest_increasing_subsequence, BlockSnapshot, DiffScratch,
    DynamicSlot, KeyedItemSnapshot, ListKey, WireTemplateId,
};
use kxed_view_core::buffer::{AttrBag, HtmlBuffer};
use kxed_view_core::reactive::{effect, is_tls_empty, memo, signal, with_runtime, ScopedRuntime};
use kxed_view_core::render::RenderSink;
use kxed_view_core::wire::{BinaryPatchFrame, KeyedPatchOp, PatchOp};
use proptest::prelude::*;
use std::collections::HashSet;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

fn lis_dp_len(arr: &[usize]) -> usize {
    let vals: Vec<usize> = arr.iter().copied().filter(|&v| v > 0).collect();
    if vals.is_empty() {
        return 0;
    }
    let mut dp = vec![1usize; vals.len()];
    for i in 0..vals.len() {
        for j in 0..i {
            if vals[j] < vals[i] {
                dp[i] = dp[i].max(dp[j] + 1);
            }
        }
    }
    dp.into_iter().max().unwrap_or(0)
}

fn apply_keyed_ops_sim(items: &mut Vec<(ListKey, String)>, ops: &[KeyedPatchOp]) {
    for op in ops {
        match op {
            KeyedPatchOp::Remove { key } => {
                let pos = items.iter().position(|(k, _)| k == key).unwrap();
                items.remove(pos);
            }
            KeyedPatchOp::Patch { key, ops: sub } => {
                let item = items.iter_mut().find(|(k, _)| k == key).unwrap();
                for sop in sub {
                    if let PatchOp::SetText { text, .. } = sop {
                        item.1 = text.clone();
                    }
                }
            }
            KeyedPatchOp::Replace { key, html } => {
                let item = items.iter_mut().find(|(k, _)| k == key).unwrap();
                item.1 = html.clone();
            }
            KeyedPatchOp::InsertBefore {
                before_key,
                key,
                html,
            } => {
                let entry = (key.clone(), html.clone());
                match before_key {
                    Some(anchor) => {
                        let pos = items.iter().position(|(k, _)| k == anchor).unwrap();
                        items.insert(pos, entry);
                    }
                    None => items.push(entry),
                }
            }
            KeyedPatchOp::MoveBefore { before_key, key } => {
                let from = items.iter().position(|(k, _)| k == key).unwrap();
                let entry = items.remove(from);
                match before_key {
                    Some(anchor) => {
                        let pos = items.iter().position(|(k, _)| k == anchor).unwrap();
                        items.insert(pos, entry);
                    }
                    None => items.push(entry),
                }
            }
        }
    }
}

fn arb_items() -> impl Strategy<Value = Vec<KeyedItemSnapshot>> {
    prop::collection::vec((0u64..20, "[a-z0-9]{1,8}"), 0..16).prop_map(|raw| {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for (k, txt) in raw {
            if seen.insert(k) {
                let mut snap = BlockSnapshot::new(WireTemplateId(10));
                snap.push_slot(DynamicSlot::Text(txt.clone()));
                out.push(KeyedItemSnapshot {
                    key: ListKey::from(k),
                    html: txt,
                    snapshot: snap,
                });
            }
        }
        out
    })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(500))]

    #[test]
    fn prop_lis_exact_length_and_strictly_increasing(
        arr in prop::collection::vec(0usize..50, 0..40)
    ) {
        let seq = longest_increasing_subsequence(&arr);
        prop_assert_eq!(seq.len(), lis_dp_len(&arr));
        for w in seq.windows(2) {
            prop_assert!(w[0] < w[1]);
            prop_assert!(arr[w[0]] < arr[w[1]]);
        }
    }

    #[test]
    fn prop_keyed_diff_and_postcard_round_trip(
        old_list in arb_items(),
        new_list in arb_items(),
    ) {
        let mut scratch = DiffScratch::new();
        let ops = diff_keyed_list(&old_list, &new_list, &mut scratch);

        let frame = BinaryPatchFrame {
            base_seq: 0,
            next_seq: 1,
            templates: vec![],
            ops: vec![PatchOp::KeyedList { slot: 0, ops }],
        };
        let bytes = frame.to_postcard_bytes().unwrap();
        let decoded = BinaryPatchFrame::from_postcard_bytes(&bytes).unwrap();
        let PatchOp::KeyedList { ops: dec_ops, .. } = &decoded.ops[0] else {
            unreachable!()
        };

        let mut sim: Vec<(ListKey, String)> = old_list
            .iter()
            .map(|i| (i.key.clone(), i.html.clone()))
            .collect();
        apply_keyed_ops_sim(&mut sim, dec_ops);

        let expected: Vec<(ListKey, String)> = new_list
            .iter()
            .map(|i| (i.key.clone(), i.html.clone()))
            .collect();
        prop_assert_eq!(sim, expected);

        // 同时校验顶层 diff_blocks
        let mut b_old = BlockSnapshot::new(WireTemplateId(1));
        b_old.push_slot(DynamicSlot::KeyedList(old_list));
        let mut b_new = BlockSnapshot::new(WireTemplateId(1));
        b_new.push_slot(DynamicSlot::KeyedList(new_list));
        let _ = diff_blocks(&b_old, &b_new, &mut scratch);
    }

    #[test]
    fn prop_memo_and_effect_panic_recovery_stays_consistent(
        panic_val in 1usize..8,
        steps in prop::collection::vec((0usize..12, any::<bool>()), 1..24),
    ) {
        let mut rt = ScopedRuntime::new();
        let obs_direct = Arc::new(AtomicUsize::new(0));
        let obs_chained = Arc::new(AtomicUsize::new(0));
        let od = Arc::clone(&obs_direct);
        let oc = Arc::clone(&obs_chained);

        let (s, m1, m2) = with_runtime(&mut rt, || {
            let s = signal(0usize);
            let m1 = memo(move || {
                let n = s.get();
                if n == panic_val {
                    panic!("memo transient failure at {n}");
                }
                n * 2
            });
            let m2 = memo(move || m1.get() + 1);
            effect(move || {
                od.store(m1.get(), Ordering::SeqCst);
            });
            effect(move || {
                oc.store(m2.get(), Ordering::SeqCst);
            });
            (s, m1, m2)
        });

        for (next_val, use_update_panic) in steps {
            if use_update_panic {
                let _ = catch_unwind(AssertUnwindSafe(|| {
                    with_runtime(&mut rt, || {
                        s.update(|v| {
                            *v = next_val;
                            panic!("update transient failure");
                        });
                    });
                }));
                prop_assert!(is_tls_empty());
                if next_val != panic_val {
                    let (got_s, got_m1, got_m2) = with_runtime(&mut rt, || {
                        // 再次同值 set 应冲刷残留 dirty_effects
                        s.set(next_val);
                        (s.get(), m1.get(), m2.get())
                    });
                    prop_assert_eq!(got_s, next_val);
                    prop_assert_eq!(got_m1, next_val * 2);
                    prop_assert_eq!(got_m2, next_val * 2 + 1);
                    prop_assert_eq!(obs_direct.load(Ordering::SeqCst), next_val * 2);
                    prop_assert_eq!(obs_chained.load(Ordering::SeqCst), next_val * 2 + 1);
                }
            } else {
                let res = catch_unwind(AssertUnwindSafe(|| {
                    with_runtime(&mut rt, || {
                        s.set(next_val);
                    });
                }));
                prop_assert!(is_tls_empty());
                if next_val == panic_val {
                    // 若值未变化（已等于 panic_val），set 返回 false 不一定会重算，否则必然 panic
                    let _ = res;
                } else {
                    prop_assert!(res.is_ok());
                    let (got_m1, got_m2) = with_runtime(&mut rt, || (m1.get(), m2.get()));
                    prop_assert_eq!(got_m1, next_val * 2);
                    prop_assert_eq!(got_m2, next_val * 2 + 1);
                    prop_assert_eq!(obs_direct.load(Ordering::SeqCst), next_val * 2);
                    prop_assert_eq!(obs_chained.load(Ordering::SeqCst), next_val * 2 + 1);
                }
            }
        }

        // 最终收尾置为一个保证不 panic 的值，验证整条链路 100% 恢复强一致
        let final_val = panic_val + 100;
        with_runtime(&mut rt, || {
            s.set(final_val);
            assert_eq!(m1.get(), final_val * 2);
            assert_eq!(m2.get(), final_val * 2 + 1);
        });
        prop_assert_eq!(obs_direct.load(Ordering::SeqCst), final_val * 2);
        prop_assert_eq!(obs_chained.load(Ordering::SeqCst), final_val * 2 + 1);
    }
}

#[test]
fn attr_bag_cow_smallvec_and_render_sink_rcdata() {
    let bag = AttrBag::new()
        .attr_static("class", "btn")
        .attr_cow("data-k", "v\"1")
        .bool_attr_static("disabled", true);
    let mut buf = HtmlBuffer::new();
    bag.write_to(&mut buf);
    assert_eq!(buf.as_str(), r#" class="btn" data-k="v&quot;1" disabled"#);

    let json = serde_json::to_string(&bag).unwrap();
    let decoded: AttrBag = serde_json::from_str(&json).unwrap();
    assert_eq!(decoded, bag);

    let mut out = HtmlBuffer::new();
    let mut assets = AssetCollector::new();
    let mut sink = RenderSink::new(&mut out, &mut assets);
    assert!(sink.should_emit_anchors());
    assert!(!sink.is_in_rcdata());
    sink.with_rcdata(|s| {
        assert!(s.is_in_rcdata());
        assert!(!s.should_emit_anchors());
        s.push_anchor("<!--kx:t-->");
        s.buf.push_static("inside");
    });
    assert!(!sink.is_in_rcdata());
    assert!(sink.should_emit_anchors());
    assert_eq!(out.as_str(), "inside");

    let mut clean_out = HtmlBuffer::new();
    let mut clean_assets = AssetCollector::new();
    let mut clean_sink = RenderSink::ssr_clean(&mut clean_out, &mut clean_assets);
    assert!(!clean_sink.should_emit_anchors());
    clean_sink.push_anchor("<!--kx:t-->");
    clean_sink.buf.push_static("clean");
    assert_eq!(clean_out.as_str(), "clean");
}
