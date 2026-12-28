use kxed_view::{
    DiffScratch,
    block::{BlockSnapshot, DynamicSlot, KeyedItemSnapshot, SnapshotRenderOp, WireTemplateId},
    prelude::*,
    render::{DispatchOutcome, Event, EventRegistry},
};
use proptest::prelude::*;

fn extract_click_ids(html: &str) -> Vec<u32> {
    html.split("data-kx-on-click=\"")
        .skip(1)
        .map(|s| s.split('"').next().unwrap().parse::<u32>().unwrap())
        .collect()
}

fn buttons(rows: &[u64], hit: Signal<u64>) -> impl View + '_ {
    view! {
        <section>
            @for id in rows key=*id {
                <button on:click=move || hit.update(|n| *n += *id)>{*id}</button>
            }
        </section>
    }
}

fn render_registered(v: &impl View, reg: &mut EventRegistry) -> String {
    let mut buf = HtmlBuffer::new();
    let mut assets = AssetCollector::new();
    v.render_to(&mut RenderSink::new(&mut buf, &mut assets).with_event_registry(reg));
    buf.into_string()
}

#[test]
fn nested_dynamic_view_expr_dispatches_distinct_outer_and_inner_buttons() {
    let mut rt = ScopedRuntime::new();
    with_runtime(&mut rt, || {
        let hit = signal(0u64);
        let inner = view! { <button on:click=move || hit.update(|n| *n += 2)>"inner"</button> };
        let outer = view! {
            <div>
                <button on:click=move || hit.update(|n| *n += 1)>"outer"</button>
                {inner}
            </div>
        };
        let html = outer.render_to_string();
        let ids = extract_click_ids(&html);
        assert_eq!(ids.len(), 2);
        assert_ne!(ids[0], ids[1]);

        assert_eq!(
            outer.dispatch_event_checked(ids[1], &Event::click()),
            DispatchOutcome::Handled
        );
        assert_eq!(hit.get(), 2);

        assert_eq!(
            outer.dispatch_event_checked(ids[0], &Event::click()),
            DispatchOutcome::Handled
        );
        assert_eq!(hit.get(), 3);

        // 同样验证 EventRegistry 路径与多层动态组合
        hit.set(0);
        let mut reg = EventRegistry::new();
        let deep = view! { <button on:click=move || hit.update(|n| *n += 8)>"deep"</button> };
        let mid = view! {
            <span>
                <button on:click=move || hit.update(|n| *n += 4)>"mid"</button>
                {deep}
            </span>
        };
        let root = view! {
            <section>
                <button on:click=move || hit.update(|n| *n += 1)>"root"</button>
                {mid}
            </section>
        };
        let reg_ids = extract_click_ids(&render_registered(&root, &mut reg));
        assert_eq!(reg_ids.len(), 3);
        assert_eq!(
            root.dispatch_event_in_registry(reg_ids[2], &Event::click(), &reg),
            DispatchOutcome::Handled
        );
        assert_eq!(hit.get(), 8);
    });
}

#[test]
fn deleted_key_70501_never_triggers_71657_and_duplicate_keys_are_ambiguous() {
    let mut rt = ScopedRuntime::new();
    with_runtime(&mut rt, || {
        let hit = signal(0u64);
        let both = buttons(&[70501, 71657], hit);
        let a = buttons(&[70501], hit);
        let b = buttons(&[71657], hit);

        let id_a = extract_click_ids(&a.render_to_string())[0];
        let both_ids = extract_click_ids(&both.render_to_string());
        assert_eq!(both_ids.len(), 2);
        assert_ne!(both_ids[0], both_ids[1]);

        // 两行共存时精准命中 70501
        assert_eq!(
            both.dispatch_event_checked(id_a, &Event::click()),
            DispatchOutcome::Handled
        );
        assert_eq!(hit.get(), 70501);

        // 删除 70501 后旧 ID 不得触发 71657
        hit.set(0);
        assert_eq!(
            b.dispatch_event_checked(id_a, &Event::click()),
            DispatchOutcome::NotFound
        );
        assert_eq!(hit.get(), 0);

        // 同键重复行返回 Ambiguous 且零调用
        let dup = buttons(&[70501, 70501], hit);
        assert_eq!(
            dup.dispatch_event_checked(id_a, &Event::click()),
            DispatchOutcome::Ambiguous
        );
        assert_eq!(hit.get(), 0);
    });
}

#[test]
fn registry_and_snapshot_insert_before_share_dispatchable_identity() {
    let mut rt = ScopedRuntime::new();
    with_runtime(&mut rt, || {
        let hit = signal(0u64);
        let mut reg = EventRegistry::new();
        let old = buttons(&[1], hit);
        let new = buttons(&[1, 2], hit);

        let _before = render_registered(&old, &mut reg);
        let after = render_registered(&new, &mut reg);
        let patch = diff_blocks(&old.snapshot(), &new.snapshot(), &mut DiffScratch::new());
        let PatchOp::KeyedList { ops, .. } = &patch[0] else {
            panic!("expected KeyedList patch");
        };
        let KeyedPatchOp::InsertBefore { html, .. } = &ops[0] else {
            panic!("expected InsertBefore op");
        };
        let inserted_id = extract_click_ids(html)[0];

        assert_eq!(
            new.dispatch_event_in_registry(inserted_id, &Event::click(), &reg),
            DispatchOutcome::Handled
        );
        assert_eq!(hit.get(), 2);

        // 对照：直接注册表 SSR 产出的按钮 ID 同样命中 2
        hit.set(0);
        let ssr_id = extract_click_ids(&after)[1];
        assert_eq!(
            new.dispatch_event_in_registry(ssr_id, &Event::click(), &reg),
            DispatchOutcome::Handled
        );
        assert_eq!(hit.get(), 2);

        // 删除 key=2 后，无论注册表 ID 还是插入物化 ID 均返回 NotFound 且零调用
        hit.set(0);
        assert_eq!(
            old.dispatch_event_in_registry(inserted_id, &Event::click(), &reg),
            DispatchOutcome::NotFound
        );
        assert_eq!(
            old.dispatch_event_in_registry(ssr_id, &Event::click(), &reg),
            DispatchOutcome::NotFound
        );
        assert_eq!(hit.get(), 0);
    });
}

#[test]
fn static_template_fingerprint_collision_never_skips_update() {
    // 这对文案的静态片段加 `S:` 前缀后 32 位 FNV-1a 值相同，内容不同必须产出 FullSync
    let old_v = view! { <p>"Item 7059"</p> };
    let new_v = view! { <p>"Item 381056"</p> };
    let ops = diff_blocks(
        &old_v.snapshot(),
        &new_v.snapshot(),
        &mut DiffScratch::new(),
    );
    assert_eq!(
        ops,
        vec![PatchOp::FullSync {
            html: "<p>Item 381056</p>".to_owned(),
        }]
    );

    // 人工构造完全相同的 32 位 WireTemplateId 碰撞，验证布局内容核对能识别
    static STATICS_A: &[&str] = &["<p>Item 7059</p>"];
    static STATICS_B: &[&str] = &["<p>Item 381056</p>"];
    static OPS_STATIC: &[SnapshotRenderOp] = &[SnapshotRenderOp::Static(0)];
    let snap_a = BlockSnapshot::with_layout(WireTemplateId(42), 0, STATICS_A, OPS_STATIC);
    let snap_b = BlockSnapshot::with_layout(WireTemplateId(42), 0, STATICS_B, OPS_STATIC);

    let forced_ops = diff_blocks(&snap_a, &snap_b, &mut DiffScratch::new());
    assert_eq!(
        forced_ops,
        vec![PatchOp::FullSync {
            html: "<p>Item 381056</p>".to_owned(),
        }]
    );

    // Keyed 列表项模板碰撞必须产出 Replace
    let mut list_old = BlockSnapshot::new(WireTemplateId(99));
    list_old.push_slot(DynamicSlot::KeyedList(vec![KeyedItemSnapshot {
        key: ListKey::UInt(1),
        html: String::new(),
        snapshot: snap_a,
    }]));
    let mut list_new = BlockSnapshot::new(WireTemplateId(99));
    list_new.push_slot(DynamicSlot::KeyedList(vec![KeyedItemSnapshot {
        key: ListKey::UInt(1),
        html: String::new(),
        snapshot: snap_b,
    }]));
    let list_ops = diff_blocks(&list_old, &list_new, &mut DiffScratch::new());
    assert_eq!(
        list_ops,
        vec![PatchOp::KeyedList {
            slot: 0,
            ops: vec![KeyedPatchOp::Replace {
                key: ListKey::UInt(1),
                html: "<p>Item 381056</p>".to_owned(),
            }],
        }]
    );
}

#[test]
fn comment_key_control_chars_cr_lf_null_fffd_stay_distinct_in_ssr_and_diff() {
    let cr_old = [("x\ny", "one"), ("x\ry", "two")];
    let cr_new = [("x\ny", "changed"), ("x\ry", "two")];
    let v_cr_old = view! { <ul>@for r in &cr_old key=r.0 { <li>{r.1}</li> }</ul> };
    let v_cr_new = view! { <ul>@for r in &cr_new key=r.0 { <li>{r.1}</li> }</ul> };
    let html_cr = v_cr_old.render_to_string();
    assert!(html_cr.contains("<!--kx:k:x%0Ay-->"), "{html_cr}");
    assert!(html_cr.contains("<!--kx:k:x%0Dy-->"), "{html_cr}");
    let ops_cr = diff_blocks(
        &v_cr_old.snapshot(),
        &v_cr_new.snapshot(),
        &mut DiffScratch::new(),
    );
    assert_eq!(
        ops_cr,
        vec![PatchOp::KeyedList {
            slot: 0,
            ops: vec![KeyedPatchOp::Patch {
                key: ListKey::Str("x\ny".to_owned()),
                ops: vec![PatchOp::SetText {
                    slot: 0,
                    text: "changed".to_owned(),
                }],
            }],
        }]
    );

    let nul_old = [("x\u{fffd}y", "one"), ("x\0y", "two")];
    let nul_new = [("x\u{fffd}y", "changed"), ("x\0y", "two")];
    let v_nul_old = view! { <ul>@for r in &nul_old key=r.0 { <li>{r.1}</li> }</ul> };
    let v_nul_new = view! { <ul>@for r in &nul_new key=r.0 { <li>{r.1}</li> }</ul> };
    let html_nul = v_nul_old.render_to_string();
    assert!(html_nul.contains("<!--kx:k:x\u{fffd}y-->"), "{html_nul}");
    assert!(html_nul.contains("<!--kx:k:x%00y-->"), "{html_nul}");
    let ops_nul = diff_blocks(
        &v_nul_old.snapshot(),
        &v_nul_new.snapshot(),
        &mut DiffScratch::new(),
    );
    assert_eq!(
        ops_nul,
        vec![PatchOp::KeyedList {
            slot: 0,
            ops: vec![KeyedPatchOp::Patch {
                key: ListKey::Str("x\u{fffd}y".to_owned()),
                ops: vec![PatchOp::SetText {
                    slot: 0,
                    text: "changed".to_owned(),
                }],
            }],
        }]
    );
}

#[test]
fn keyed_list_wire_key_256b_limit_and_utf8_boundary_fallback() {
    let mut s = DiffScratch::new();
    let k256 = "a".repeat(256);
    let k257 = "a".repeat(257);
    let k_utf8_ok = "中".repeat(85); // 255 UTF-8 bytes
    let k_utf8_over = "中".repeat(86); // 258 UTF-8 bytes (86 chars)

    for (key, expect_replace) in [
        (&k256, false),
        (&k257, true),
        (&k_utf8_ok, false),
        (&k_utf8_over, true),
    ] {
        let old = [(key.as_str(), "v1")];
        let new = [(key.as_str(), "v2")];
        let v1 = view! { <ul>@for r in &old key=r.0 { <li>{r.1}</li> }</ul> };
        let v2 = view! { <ul>@for r in &new key=r.0 { <li>{r.1}</li> }</ul> };
        let ops = diff_blocks(&v1.snapshot(), &v2.snapshot(), &mut s);
        assert_eq!(ops.len(), 1);
        if expect_replace {
            assert!(
                matches!(&ops[0], PatchOp::ReplaceBlock { slot: 0, html } if html.contains("v2"))
            );
        } else {
            assert!(matches!(&ops[0], PatchOp::KeyedList { slot: 0, .. }));
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 64, failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn prop_deleted_key_never_triggers_remaining_rows(
        keys in prop::collection::hash_set(1u64..1_000_000, 2..10),
        pick in 0usize..10,
    ) {
        let all: Vec<u64> = keys.into_iter().collect();
        let idx = pick % all.len();
        let removed_key = all[idx];
        let mut remaining = all.clone();
        remaining.remove(idx);

        let mut rt = ScopedRuntime::new();
        with_runtime(&mut rt, || {
            let hit = signal(0u64);
            let before = buttons(&all, hit);
            let after = buttons(&remaining, hit);
            let ids = extract_click_ids(&before.render_to_string());
            let removed_id = ids[idx];

            prop_assert_eq!(
                before.dispatch_event_checked(removed_id, &Event::click()),
                DispatchOutcome::Handled
            );
            prop_assert_eq!(hit.get(), removed_key);

            hit.set(0);
            prop_assert_eq!(
                after.dispatch_event_checked(removed_id, &Event::click()),
                DispatchOutcome::NotFound
            );
            prop_assert_eq!(hit.get(), 0);
            Ok(())
        })?;
    }
}
