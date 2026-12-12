use kxed_view_core::assets::{Asset, AssetCollector};
use kxed_view_core::block::{
    diff_blocks, diff_keyed_list, longest_increasing_subsequence, BlockSnapshot, DiffScratch,
    DynamicSlot, KeyedItemSnapshot, ListKey, WireTemplateId, JS_MAX_SAFE_INTEGER,
};
use kxed_view_core::buffer::{
    escape_attr_into, escape_text_into, is_safe_attr_name, is_safe_url, AttrBag, HtmlBuffer,
    PreEscaped,
};
use kxed_view_core::cache::{CacheKey, ComponentCache, DepStore};
use kxed_view_core::elements::{self, GlobalAttributes, HtmlElement};
use kxed_view_core::reactive::{
    batch, create_child_owner, dispose_owner, effect, emit_op, is_tls_empty, memo, on_cleanup,
    signal, try_signal, with_owner, with_runtime, MountOp, ReactiveLimits, RuntimeError,
    ScopedRuntime,
};
use kxed_view_core::render::{
    call_event_handler, BoxView, CompiledView, DynView, EvalMode, Event, Lazy, RenderSink,
    RenderSsr, RenderSsrExt, View,
};
use kxed_view_core::wire::{
    BinaryPatchFrame, HydrateManifest, JsonPatchFrame, KeyedPatchOp, PatchOp, WireTemplateDef,
};
use proptest::prelude::*;
use std::collections::HashSet;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

#[test]
fn test_escape_and_security_guards() {
    let mut out = String::new();
    escape_text_into(&mut out, "plain text 123");
    assert_eq!(out, "plain text 123");
    out.clear();
    escape_text_into(&mut out, "<a & b>");
    assert_eq!(out, "&lt;a &amp; b&gt;");

    out.clear();
    escape_attr_into(&mut out, "a\"b'c<d>&");
    assert_eq!(out, "a&quot;b&#39;c&lt;d&gt;&amp;");

    assert!(is_safe_attr_name("data-id"));
    assert!(is_safe_attr_name("aria-label"));
    assert!(is_safe_attr_name("@click"));
    assert!(is_safe_attr_name(":class"));
    assert!(is_safe_attr_name("x-on:click"));
    assert!(!is_safe_attr_name("onclick"));
    assert!(!is_safe_attr_name("ONERROR"));
    assert!(!is_safe_attr_name("bad attr"));
    assert!(!is_safe_attr_name(""));

    assert!(is_safe_url("/users/1"));
    assert!(is_safe_url("https://example.test/a"));
    assert!(is_safe_url("mailto:test@example.test"));
    assert!(!is_safe_url("javascript:alert(1)"));
    assert!(!is_safe_url("  JaVa\tScRiPt:alert(1)"));
    assert!(!is_safe_url("vbscript:msgbox(1)"));
    assert!(!is_safe_url("data:text/html,<script>alert(1)</script>"));

    let bag = AttrBag::new()
        .attr("class", "btn")
        .attr("onclick", "evil()")
        .attr("href", "javascript:evil()")
        .attr("data-ok", "1\"2")
        .bool_attr("disabled", true);
    let mut buf = HtmlBuffer::new();
    bag.write_to(&mut buf);
    assert_eq!(buf.as_str(), " class=\"btn\" data-ok=\"1&quot;2\" disabled");
}

#[test]
fn test_assets_dedup_and_render_sink_dyn_boundary() {
    let plugin_view = Lazy(|sink: &mut RenderSink<'_>| {
        sink.push_asset(Asset::InlineCss {
            key: "rating".into(),
            css: ".rating{color:orange}</style><script>x</script>".into(),
        });
        sink.push_asset(Asset::InlineCss {
            key: "rating".into(),
            css: "duplicate".into(),
        });
        sink.buf.push_static("<span class=\"rating\">5</span>");
    });

    let dyn_ref: DynView<'_> = &plugin_view;
    let boxed: BoxView<'_> = Box::new(PreEscaped("<b>ok</b>"));

    let mut buf = HtmlBuffer::new();
    let mut collector = AssetCollector::new();
    {
        let mut sink = RenderSink::new(&mut buf, &mut collector);
        dyn_ref.render_to(&mut sink);
        boxed.render_to(&mut sink);
    }
    assert_eq!(buf.as_str(), "<span class=\"rating\">5</span><b>ok</b>");
    let assets = collector.finish();
    assert_eq!(assets.len(), 1);
    let mut head = HtmlBuffer::new();
    assets.render_head_tags(&mut head);
    assert!(head.as_str().contains("<\\/style>"));
}

#[test]
fn test_elements_extensible_by_external_trait() {
    trait CustomPluginAttrs: HtmlElement {
        fn kx_plugin(&self) {}
    }
    impl<T: HtmlElement> CustomPluginAttrs for T {}

    let d = elements::Div;
    d.class();
    d.kx_plugin();
    let b = elements::Button;
    b.r#type();
    b.disabled();
    let a = elements::A;
    a.href();
}

#[test]
fn test_compiled_view_and_event_handler_dispatch() {
    let clicked = Arc::new(AtomicUsize::new(0));
    let c1 = Arc::clone(&clicked);
    let view = CompiledView::new(WireTemplateId(1), &["<div>", "</div>"], 1, move |mode| {
        match mode {
            EvalMode::Ssr(sink) => {
                sink.buf.push_static("<div>hello</div>");
            }
            EvalMode::Snapshot(snap) => {
                snap.push_slot(DynamicSlot::Text("hello".into()));
            }
            EvalMode::EvalSlot { slot_id: 0, out } => {
                *out = Some(DynamicSlot::Text("hello".into()));
            }
            EvalMode::DispatchEvent {
                handler_id: 0,
                event,
                dispatched,
                ..
            } => {
                *dispatched = true;
                call_event_handler(
                    &|| {
                        c1.fetch_add(1, Ordering::SeqCst);
                    },
                    event,
                );
            }
            _ => {}
        }
    });

    assert_eq!(view.render_to_string(), "<div>hello</div>");
    assert_eq!(view.snapshot().slots.len(), 1);
    assert_eq!(view.eval_slot(0), Some(DynamicSlot::Text("hello".into())));
    view.dispatch_event(0, &Event::click());
    assert_eq!(clicked.load(Ordering::SeqCst), 1);
}

#[test]
fn test_c1_cross_runtime_isolation() {
    let mut page_a = ScopedRuntime::new();
    let mut page_b = ScopedRuntime::new();
    let id_a = page_a.runtime_id();
    let id_b = page_b.runtime_id();

    let sig_a = with_runtime(&mut page_a, || signal(10i32));
    let memo_a = with_runtime(&mut page_a, || memo(move || sig_a.get() * 2));
    let sig_b = with_runtime(&mut page_b, || signal(20i32));

    with_runtime(&mut page_b, || {
        assert_eq!(
            sig_a.try_get(),
            Err(RuntimeError::CrossRuntimeAccess {
                expected: id_a,
                active: id_b
            })
        );
        assert_eq!(
            sig_a.try_set(99),
            Err(RuntimeError::CrossRuntimeAccess {
                expected: id_a,
                active: id_b
            })
        );
        assert_eq!(
            memo_a.try_get(),
            Err(RuntimeError::CrossRuntimeAccess {
                expected: id_a,
                active: id_b
            })
        );
        assert_eq!(sig_b.get(), 20);
    });
    assert!(is_tls_empty());
}

#[test]
fn test_c2_panic_inside_update_keeps_memo_consistent() {
    let mut rt = ScopedRuntime::new();
    let (s, m) = with_runtime(&mut rt, || {
        let s = signal(1i32);
        let m = memo(move || s.get() * 2);
        assert_eq!(m.get(), 2);
        (s, m)
    });

    let res = catch_unwind(AssertUnwindSafe(|| {
        with_runtime(&mut rt, || {
            s.update(|v| {
                *v = 2;
                panic!("boom");
            });
        });
    }));
    assert!(res.is_err());
    assert!(is_tls_empty());

    with_runtime(&mut rt, || {
        assert_eq!(s.get(), 2);
        assert_eq!(m.get(), 4);
    });
}

#[test]
fn test_c3_effect_survives_panic_and_reentrant_updates_work() {
    let mut rt = ScopedRuntime::new();
    let obs = Arc::new(AtomicUsize::new(0));
    let obs_c = Arc::clone(&obs);

    let (a, b, m) = with_runtime(&mut rt, || {
        let a = signal(1usize);
        let b = signal(5usize);
        let m = memo(move || b.get() * 2);
        effect(move || {
            let v = a.get();
            if v == 2 {
                panic!("transient effect panic");
            }
            obs_c.store(v, Ordering::SeqCst);
        });
        (a, b, m)
    });

    assert_eq!(obs.load(Ordering::SeqCst), 1);

    let caught = catch_unwind(AssertUnwindSafe(|| {
        with_runtime(&mut rt, || {
            a.set(2);
        });
    }));
    assert!(caught.is_err());
    assert!(is_tls_empty());

    // 后续正常更新仍触发 Effect，且支持嵌套 update 读 b 与脏 Memo
    with_runtime(&mut rt, || {
        b.set(10);
        let (_, mb) = batch(|| {
            a.update(|v| {
                *v = b.get() + m.get();
            });
            emit_op(MountOp::SetText {
                node_id: 1,
                text: "t1".into(),
            });
            emit_op(MountOp::SetText {
                node_id: 1,
                text: "t2".into(),
            });
        });
        assert_eq!(mb.len(), 1);
        assert_eq!(a.get(), 30);
    });
    assert_eq!(obs.load(Ordering::SeqCst), 30);
}

#[test]
fn test_owner_disposal_cleanups_and_quota_limits() {
    let mut rt = ScopedRuntime::with_limits(ReactiveLimits {
        max_signals: 2,
        max_memos: 2,
        max_effects: 2,
        max_owners: 4,
    });
    let root = rt.root_owner();
    let cleaned = Arc::new(AtomicUsize::new(0));
    let cleaned_c = Arc::clone(&cleaned);

    with_runtime(&mut rt, || {
        let child = create_child_owner(root).unwrap();
        let s1 = with_owner(child, || {
            on_cleanup(move || {
                cleaned_c.fetch_add(1, Ordering::SeqCst);
            });
            let s = signal(1i32);
            let _ = signal(2i32);
            assert!(matches!(
                try_signal(3i32),
                Err(RuntimeError::QuotaExceeded { kind: "signals", .. })
            ));
            s
        })
        .unwrap();

        dispose_owner(child).unwrap();
        assert_eq!(cleaned.load(Ordering::SeqCst), 1);
        assert_eq!(s1.try_get(), Err(RuntimeError::Disposed));
    });
    assert_eq!(rt.live_counts().signals, 0);
    assert_eq!(rt.live_counts().owners, 1);
}

#[test]
fn test_c4_and_c6_wire_frames_and_hydrate_manifest() {
    let max_id = WireTemplateId(u32::MAX);
    assert!(max_id.is_js_safe());
    assert!(max_id.as_u64() <= JS_MAX_SAFE_INTEGER);

    let delta = JsonPatchFrame {
        base_seq: 1,
        next_seq: 2,
        templates: vec![],
        ops: vec![PatchOp::SetText {
            slot: 0,
            text: "ok".into(),
        }],
    };
    let json = delta.to_json_bytes().unwrap();
    assert!(!std::str::from_utf8(&json).unwrap().contains("templates"));
    assert_eq!(JsonPatchFrame::from_json_bytes(&json).unwrap(), delta);

    let bin = delta.clone().into_binary();
    let encoded = bin.to_postcard_bytes().unwrap();
    assert_eq!(BinaryPatchFrame::from_postcard_bytes(&encoded).unwrap(), bin);

    let manifest = HydrateManifest {
        version: 1,
        seq: 0,
        root_template: WireTemplateId(1),
        slot_count: 2,
        templates: vec![WireTemplateDef {
            id: WireTemplateId(1),
            html: "</script><div>hi</div>".into(),
            slot_count: 2,
        }],
    };
    let safe = manifest.to_safe_json().unwrap();
    assert!(!safe.contains("</script>"));
}

#[test]
fn test_component_cache_tenant_isolation_and_epoch_invalidation() {
    let store = DepStore::new(4);
    let mut cache: ComponentCache<u32, String> = ComponentCache::default();

    let k_t1 = CacheKey::new(1, 100, 1);
    let k_t2 = CacheKey::new(1, 200, 1);

    let v1 = cache
        .get_or_render(k_t1.clone(), 1, &store, |tr| {
            tr.track(0);
            "tenant-100".to_owned()
        })
        .clone();
    let v2 = cache
        .get_or_render(k_t2.clone(), 1, &store, |tr| {
            tr.track(0);
            "tenant-200".to_owned()
        })
        .clone();
    assert_eq!(v1, "tenant-100");
    assert_eq!(v2, "tenant-200");
    assert_eq!(cache.misses(), 2);

    // 命中快路径
    let _ = cache.get_or_render(k_t1.clone(), 1, &store, |_| unreachable!());
    assert_eq!(cache.hits(), 1);

    // 依赖 bump 失效
    store.bump(0);
    let v1_new = cache
        .get_or_render(k_t1, 1, &store, |tr| {
            tr.track(0);
            "tenant-100-v2".to_owned()
        })
        .clone();
    assert_eq!(v1_new, "tenant-100-v2");
    assert_eq!(cache.misses(), 3);
}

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
    fn prop_keyed_diff_and_postcard_roundtrip(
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
fn test_attr_bag_cow_smallvec_and_render_sink_rcdata() {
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
    assert!(!sink.in_rcdata());
    sink.with_rcdata(|s| {
        assert!(s.in_rcdata());
        assert!(!s.should_emit_anchors());
        s.push_anchor("<!--kx:t-->");
        s.buf.push_static("inside");
    });
    assert!(!sink.in_rcdata());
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
