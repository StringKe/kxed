use kxed_view::{
    CacheKey, ComponentCache, DepStore, DiffScratch, create_child_owner, diff_blocks_with_registry,
    dispose_owner,
    prelude::*,
    render::{DispatchOutcome, Event, EventRegistry, INTERNED_EVENT_ID_BIT},
    with_owner,
};

fn extract_click_ids(html: &str) -> Vec<u32> {
    html.split("data-kx-on-click=\"")
        .skip(1)
        .map(|s| s.split('"').next().unwrap().parse::<u32>().unwrap())
        .collect()
}

fn render_registered(v: &impl View, reg: &mut EventRegistry) -> String {
    let mut buf = HtmlBuffer::new();
    let mut assets = AssetCollector::new();
    v.render_to(&mut RenderSink::new(&mut buf, &mut assets).with_event_registry(reg));
    buf.into_string()
}

fn branch_with_dynamic_inner(show: bool, hit: Signal<u64>) -> impl View {
    let inner = view! {
        <button on:click=move || hit.update(|n| *n += 2)>"inner"</button>
    };
    view! {
        <div>
            <button on:click=move || hit.update(|n| *n += 1)>"outer"</button>
            @if show { {inner} }
        </div>
    }
}

#[test]
fn dynamic_subview_branch_replace_preserves_full_event_path() {
    let mut rt = ScopedRuntime::new();
    with_runtime(&mut rt, || {
        let hit = signal(0u64);
        let off = branch_with_dynamic_inner(false, hit);
        let on = branch_with_dynamic_inner(true, hit);

        let ssr_ids = extract_click_ids(&on.render_to_string());
        assert_eq!(ssr_ids.len(), 2);
        assert_eq!(
            on.dispatch_event_checked(ssr_ids[1], &Event::click()),
            DispatchOutcome::Handled
        );
        assert_eq!(hit.get(), 2);

        hit.set(0);
        let patch = diff_blocks(&off.snapshot(), &on.snapshot(), &mut DiffScratch::new());
        let PatchOp::ReplaceBlock { html, .. } = &patch[0] else {
            panic!("expected ReplaceBlock, got {patch:?}");
        };
        let replaced_ids = extract_click_ids(html);
        assert_eq!(replaced_ids.len(), 1);
        assert_eq!(replaced_ids[0], ssr_ids[1]);
        assert_eq!(
            on.dispatch_event_checked(replaced_ids[0], &Event::click()),
            DispatchOutcome::Handled
        );
        assert_eq!(hit.get(), 2);

        // 同表 EventRegistry 增量物化同样精准命中内层 +2
        hit.set(0);
        let mut reg = EventRegistry::new();
        let reg_patch = diff_blocks_with_registry(
            &off.snapshot(),
            &on.snapshot(),
            &mut DiffScratch::new(),
            &mut reg,
        );
        let PatchOp::ReplaceBlock { html: reg_html, .. } = &reg_patch[0] else {
            panic!("expected ReplaceBlock, got {reg_patch:?}");
        };
        let reg_id = extract_click_ids(reg_html)[0];
        assert_eq!(
            on.dispatch_event_in_registry(reg_id, &Event::click(), &reg),
            DispatchOutcome::Handled
        );
        assert_eq!(hit.get(), 2);
    });
}

#[test]
fn event_registry_materializes_same_table_and_rejects_unregistered_root_ids() {
    let mut rt = ScopedRuntime::new();
    with_runtime(&mut rt, || {
        let hit = signal(0u64);
        let root = view! {
            <div>
                <button on:click=move || hit.update(|n| *n += 1)>"a"</button>
                <button on:click=move || hit.update(|n| *n += 2)>"b"</button>
            </div>
        };
        let mut reg = EventRegistry::new();
        let ssr_reg_html = render_registered(&root, &mut reg);
        let ssr_reg_ids = extract_click_ids(&ssr_reg_html);
        assert_eq!(
            root.dispatch_event_in_registry(ssr_reg_ids[1], &Event::click(), &reg),
            DispatchOutcome::Handled
        );
        assert_eq!(hit.get(), 2);

        // 未登记普通 snapshot ID [0, 1] 交给页级 EventRegistry 必须拒绝，绝不误触发按钮 a
        hit.set(0);
        let plain_snap_html = root.snapshot().materialize_html();
        let plain_ids = extract_click_ids(&plain_snap_html);
        assert_eq!(plain_ids, vec![0, 1]);
        assert_eq!(
            root.dispatch_event_in_registry(plain_ids[1], &Event::click(), &reg),
            DispatchOutcome::NotFound
        );
        assert_eq!(hit.get(), 0);

        // 使用同表物化接口后，ID 与注册表 SSR 完全一致并精准命中按钮 b
        let reg_snap_html = root.snapshot().materialize_html_with_registry(&mut reg);
        let reg_snap_ids = extract_click_ids(&reg_snap_html);
        assert_eq!(reg_snap_ids, ssr_reg_ids);
        assert_eq!(
            root.dispatch_event_in_registry(reg_snap_ids[1], &Event::click(), &reg),
            DispatchOutcome::Handled
        );
        assert_eq!(hit.get(), 2);

        // 反向隔离：EventRegistry ID 交给非注册表派发必须返回 NotFound
        hit.set(0);
        assert_eq!(
            root.dispatch_event_checked(ssr_reg_ids[0], &Event::click()),
            DispatchOutcome::NotFound
        );
        assert_eq!(hit.get(), 0);
    });
}

#[test]
fn interned_event_ids_are_order_independent_and_reject_stale_sequential_id() {
    let mut rt = ScopedRuntime::new();
    with_runtime(&mut rt, || {
        let hit = signal(0u64);
        let make_rows = |rows: &'static [u64]| {
            view! {
                <section>
                    @for id in rows key=*id {
                        <button on:click=move || hit.update(|n| *n += *id)>{*id}</button>
                    }
                </section>
            }
        };

        // 先预热 [22]，再渲染 [11, 22]：11 与 22 的确定性 ID 不受顺序影响
        let warm = make_rows(&[22]);
        let warm_id_22 = extract_click_ids(&warm.render_to_string())[0];
        let rows = make_rows(&[11, 22]);
        let row_ids = extract_click_ids(&rows.render_to_string());
        assert_eq!(row_ids[1], warm_id_22);
        assert_ne!(row_ids[0], row_ids[1]);

        // 旧顺序编号 0x8000_0001 (2147483649) 绝不能误命中 22
        assert_eq!(
            rows.dispatch_event_checked(INTERNED_EVENT_ID_BIT | 1, &Event::click()),
            DispatchOutcome::NotFound
        );
        assert_eq!(hit.get(), 0);

        // 派发 11 的确定性 ID 精准命中 11；行 11 不存在时拒绝且不误命中 22
        assert_eq!(
            rows.dispatch_event_checked(row_ids[0], &Event::click()),
            DispatchOutcome::Handled
        );
        assert_eq!(hit.get(), 11);

        hit.set(0);
        assert_eq!(
            warm.dispatch_event_checked(row_ids[0], &Event::click()),
            DispatchOutcome::NotFound
        );
        assert_eq!(hit.get(), 0);
    });
}

#[test]
fn explicit_snapshot_noscript_and_iframe_align_sibling_slots_and_upgrade_inner_changes() {
    let noscript_view = |title: &'static str, s: &'static str| {
        view! {
            <div>
                <noscript><i title={title}></i></noscript>
                <p>{s}</p>
                <p>{"B"}</p>
            </div>
        }
    };
    let html_ns = noscript_view("hidden", "A").render_to_string();
    assert!(html_ns.contains("<noscript data-kx-s=\"0\"><i title=\"hidden\"></i></noscript>"));
    let ops_ns = diff_blocks(
        &noscript_view("hidden", "A").snapshot(),
        &noscript_view("hidden", "A2").snapshot(),
        &mut DiffScratch::new(),
    );
    assert_eq!(
        ops_ns,
        vec![PatchOp::SetText {
            slot: 1,
            text: "A2".to_owned(),
        }]
    );
    let inner_change_ns = diff_blocks(
        &noscript_view("hidden", "A").snapshot(),
        &noscript_view("shown", "A").snapshot(),
        &mut DiffScratch::new(),
    );
    assert!(matches!(
        inner_change_ns.as_slice(),
        [PatchOp::FullSync { .. }]
    ));

    let iframe_view = |fallback: &'static str, s: &'static str| {
        view! {
            <div>
                <iframe>{fallback}</iframe>
                <p>{s}</p>
                <p>{"B"}</p>
            </div>
        }
    };
    let html_if = iframe_view("fallback", "A").render_to_string();
    assert!(html_if.contains("<iframe data-kx-s=\"0\">fallback</iframe>"));
    let ops_if = diff_blocks(
        &iframe_view("fallback", "A").snapshot(),
        &iframe_view("fallback", "A2").snapshot(),
        &mut DiffScratch::new(),
    );
    assert_eq!(
        ops_if,
        vec![PatchOp::SetText {
            slot: 1,
            text: "A2".to_owned(),
        }]
    );
    let inner_change_if = diff_blocks(
        &iframe_view("fallback", "A").snapshot(),
        &iframe_view("fallback2", "A").snapshot(),
        &mut DiffScratch::new(),
    );
    assert!(matches!(
        inner_change_if.as_slice(),
        [PatchOp::FullSync { .. }]
    ));

    // noembed / noframes / xmp 同样不向内部写入水合注释锚点
    let other_raw = view! {
        <div>
            <noembed>{"e"}</noembed>
            <noframes>{"f"}</noframes>
            <xmp>{"x"}</xmp>
        </div>
    }
    .render_to_string();
    assert!(other_raw.contains("<noembed data-kx-s=\"0\">e</noembed>"));
    assert!(other_raw.contains("<noframes data-kx-s=\"1\">f</noframes>"));
    assert!(other_raw.contains("<xmp data-kx-s=\"2\">x</xmp>"));
}

#[test]
fn component_cache_isolates_distinct_dep_stores() {
    let store_a = DepStore::new(2);
    let store_b = DepStore::new(2);
    store_a.bump(0);
    store_b.bump(1);

    let mut cache = ComponentCache::default();
    let key = CacheKey::new(1, 1, 1);
    let first = *cache.get_or_render(key.clone(), (), &store_a, |t| t.track(0));
    let second = *cache.get_or_render(key, (), &store_b, |t| t.track(0));
    assert_eq!(first, 2);
    assert_eq!(second, 1);
    assert_eq!(second, store_b.epoch(0));
    assert_eq!(cache.misses(), 2);
    assert_eq!(cache.hits(), 0);
}

#[test]
fn disposed_memo_subscriber_does_not_corrupt_outer_effect_tracking() {
    let mut rt = ScopedRuntime::new();
    let root = rt.root_owner();
    let shown_val = with_runtime(&mut rt, || {
        let a = signal(0u32);
        let m = memo(move || a.get());
        let _ = m.get();
        let child = create_child_owner(root).unwrap();
        with_owner(child, || {
            effect(move || {
                let _ = m.get();
            })
        })
        .unwrap();
        dispose_owner(child).unwrap();

        let b = signal(0u32);
        let shown = signal(0u32);
        effect(move || {
            a.set(1);
            shown.set(b.get());
        });
        b.set(42);
        shown.get()
    });
    assert_eq!(shown_val, 42);
}
