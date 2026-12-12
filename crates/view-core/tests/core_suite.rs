use kxed_view_core::assets::{Asset, AssetCollector};
use kxed_view_core::block::{DynamicSlot, WireTemplateId, JS_MAX_SAFE_INTEGER};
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
    BinaryPatchFrame, HydrateManifest, JsonPatchFrame, PatchOp, WireTemplateDef,
};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

#[test]
fn escape_and_security_guards() {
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
fn assets_dedup_and_render_sink_dyn_boundary() {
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
fn elements_extensible_by_external_trait() {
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
fn compiled_view_and_event_handler_dispatch() {
    let clicked = Arc::new(AtomicUsize::new(0));
    let c1 = Arc::clone(&clicked);
    let view = CompiledView::new(
        WireTemplateId(1),
        &["<div>", "</div>"],
        1,
        move |mode| match mode {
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
        },
    );

    assert_eq!(view.render_to_string(), "<div>hello</div>");
    assert_eq!(view.snapshot().slots.len(), 1);
    assert_eq!(view.eval_slot(0), Some(DynamicSlot::Text("hello".into())));
    view.dispatch_event(0, &Event::click());
    assert_eq!(clicked.load(Ordering::SeqCst), 1);
}

#[test]
fn c1_cross_runtime_isolation() {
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
fn c2_panic_inside_update_keeps_memo_consistent() {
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
fn c3_effect_survives_panic_and_reentrant_updates_work() {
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
fn owner_disposal_cleanups_and_quota_limits() {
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
                Err(RuntimeError::QuotaExceeded {
                    kind: "signals",
                    ..
                })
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
fn c4_and_c6_wire_frames_and_hydrate_manifest() {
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
    assert_eq!(
        BinaryPatchFrame::from_postcard_bytes(&encoded).unwrap(),
        bin
    );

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
fn component_cache_tenant_isolation_and_epoch_invalidation() {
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
