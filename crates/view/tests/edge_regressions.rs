use kxed_view::{
    DiffScratch,
    prelude::*,
    render::{DispatchOutcome, Event, EventRegistry, REGISTRY_EVENT_ID_BIT},
};
use proptest::prelude::*;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering::SeqCst},
};

fn extract_click_ids(html: &str) -> Vec<u32> {
    html.split("data-kx-on-click=\"")
        .skip(1)
        .map(|s| s.split('"').next().unwrap().parse::<u32>().unwrap())
        .collect()
}

#[derive(Default)]
struct WeightButtonProps {
    weight: u64,
    hits: Option<Arc<AtomicUsize>>,
}

#[allow(non_snake_case)]
fn WeightButton(props: WeightButtonProps) -> impl View {
    let weight = props.weight;
    let hits = props.hits;
    view! {
        <button on:click={
            let h = hits.clone();
            move || {
                if let Some(ref counter) = h {
                    counter.fetch_add(weight as usize, SeqCst);
                }
            }
        }>{weight}</button>
    }
}

#[test]
fn sibling_if_and_match_components_produce_distinct_event_ids() {
    let hits = Arc::new(AtomicUsize::new(0));
    let h1 = Arc::clone(&hits);
    let h2 = Arc::clone(&hits);
    let h3 = Arc::clone(&hits);
    let v = view! {
        <div>
            @if true { <WeightButton weight={1u64} hits={Some(h1.clone())} /> }
            @if true { <WeightButton weight={2u64} hits={Some(h2.clone())} /> }
            @match 1u8 {
                1 => { <WeightButton weight={4u64} hits={Some(h3.clone())} /> }
                _ => { <span>"none"</span> }
            }
        </div>
    };
    let html = v.render_to_string();
    let ids = extract_click_ids(&html);
    assert_eq!(ids.len(), 3);
    assert_ne!(ids[0], ids[1]);
    assert_ne!(ids[1], ids[2]);
    assert_ne!(ids[0], ids[2]);

    assert_eq!(
        v.dispatch_event_checked(ids[1], &Event::click()),
        DispatchOutcome::Handled
    );
    assert_eq!(hits.load(SeqCst), 2);
    assert_eq!(
        v.dispatch_event_checked(ids[2], &Event::click()),
        DispatchOutcome::Handled
    );
    assert_eq!(hits.load(SeqCst), 6);
}

#[test]
fn keyed_for_formerly_colliding_keys_8942_16615_dispatch_accurately() {
    let mut rt = ScopedRuntime::new();
    with_runtime(&mut rt, || {
        let total = signal(0u64);
        let ids = [8942u64, 16615u64];
        let v = view! {
            <section>
                @for id in &ids key=*id {
                    <button on:click=move || total.update(|n| *n += *id)>{*id}</button>
                }
            </section>
        };
        let html = v.render_to_string();
        let events = extract_click_ids(&html);
        assert_eq!(events.len(), 2);
        assert_ne!(events[0], events[1]);
        assert_eq!(
            v.dispatch_event_checked(events[1], &Event::click()),
            DispatchOutcome::Handled
        );
        assert_eq!(total.get(), 16615);
    });
}

#[test]
fn event_registry_guarantees_collision_free_dispatch_across_reorder_and_delete() {
    let mut rt = ScopedRuntime::new();
    with_runtime(&mut rt, || {
        let total = signal(0u64);
        let mut registry = EventRegistry::new();

        let render_with_reg = |rows: &[u64], reg: &mut EventRegistry| -> Vec<u32> {
            let v = view! {
                <ul>
                    @for id in rows key=*id {
                        <li><button on:click=move || total.update(|n| *n += *id)>{*id}</button></li>
                    }
                </ul>
            };
            let mut buf = HtmlBuffer::new();
            let mut assets = AssetCollector::new();
            let mut sink = RenderSink::new(&mut buf, &mut assets).with_event_registry(reg);
            v.render_to(&mut sink);
            extract_click_ids(buf.as_str())
        };

        let r = |seq: u32| REGISTRY_EVENT_ID_BIT | seq;
        let initial = [8942u64, 16615, 42];
        let ids = render_with_reg(&initial, &mut registry);
        assert_eq!(ids, vec![r(1), r(2), r(3)]);

        // Reordered: same registry IDs map to the exact same row keys
        let reordered = [42u64, 8942, 16615];
        let reordered_ids = render_with_reg(&reordered, &mut registry);
        assert_eq!(reordered_ids, vec![r(3), r(1), r(2)]);

        let v_reordered = view! {
            <ul>
                @for id in &reordered key=*id {
                    <li><button on:click=move || total.update(|n| *n += *id)>{*id}</button></li>
                }
            </ul>
        };
        assert_eq!(
            v_reordered.dispatch_event_in_registry(ids[1], &Event::click(), &registry),
            DispatchOutcome::Handled
        );
        assert_eq!(total.get(), 16615);

        // Deleted row: clicking expired ID returns NotFound and invokes zero handlers
        let deleted = [42u64, 8942];
        let v_deleted = view! {
            <ul>
                @for id in &deleted key=*id {
                    <li><button on:click=move || total.update(|n| *n += *id)>{*id}</button></li>
                }
            </ul>
        };
        assert_eq!(
            v_deleted.dispatch_event_in_registry(ids[1], &Event::click(), &registry),
            DispatchOutcome::NotFound
        );
        assert_eq!(total.get(), 16615);
    });
}

#[test]
fn string_ampersand_entity_pair_and_bool_keys_align_ssr_and_diff() {
    let a = [("&", "one"), ("&amp;", "two"), ("a-->b", "three")];
    let b = [("&", "one"), ("&amp;", "changed"), ("a-->b", "updated")];
    let va = view! { <ul>@for r in &a key=r.0 { <li>{r.1}</li> }</ul> };
    let vb = view! { <ul>@for r in &b key=r.0 { <li>{r.1}</li> }</ul> };

    let html_a = va.render_to_string();
    assert!(html_a.contains("<!--kx:k:&-->"));
    assert!(html_a.contains("<!--kx:k:&amp;-->"));
    assert!(html_a.contains("<!--kx:k:a%2D%2D%3Eb-->"));

    let ops = diff_blocks(&va.snapshot(), &vb.snapshot(), &mut DiffScratch::new());
    assert_eq!(
        ops,
        vec![PatchOp::KeyedList {
            slot: 0,
            ops: vec![
                KeyedPatchOp::Patch {
                    key: ListKey::Str("&amp;".into()),
                    ops: vec![PatchOp::SetText {
                        slot: 0,
                        text: "changed".into(),
                    }],
                },
                KeyedPatchOp::Patch {
                    key: ListKey::Str("a-->b".into()),
                    ops: vec![PatchOp::SetText {
                        slot: 0,
                        text: "updated".into(),
                    }],
                },
            ],
        }]
    );

    let ba = [(true, "yes"), (false, "no")];
    let bb = [(true, "yes"), (false, "changed")];
    let vba = view! { <ul>@for r in &ba key=r.0 { <li>{r.1}</li> }</ul> };
    let vbb = view! { <ul>@for r in &bb key=r.0 { <li>{r.1}</li> }</ul> };
    assert!(vba.render_to_string().contains("<!--kx:k:false-->"));
    let b_ops = diff_blocks(&vba.snapshot(), &vbb.snapshot(), &mut DiffScratch::new());
    assert_eq!(
        b_ops,
        vec![PatchOp::KeyedList {
            slot: 0,
            ops: vec![KeyedPatchOp::Patch {
                key: ListKey::Str("false".into()),
                ops: vec![PatchOp::SetText {
                    slot: 0,
                    text: "changed".into(),
                }],
            }],
        }]
    );
}

#[test]
fn textarea_dynamic_emits_data_kx_s_and_keeps_sibling_slots_aligned() {
    let v1 = view! { <article><textarea>{"first"}</textarea><p>{"tail"}</p></article> };
    let v2 = view! { <article><textarea>{"second"}</textarea><p>{"tail"}</p></article> };
    let v3 = view! { <article><textarea>{"second"}</textarea><p>{"tail2"}</p></article> };

    assert_eq!(
        v1.render_to_string(),
        r#"<article><textarea data-kx-s="0">first</textarea><p><!--kx:t-->tail<!--/kx:t--></p></article>"#
    );
    assert_eq!(
        v1.render_to_clean_string(),
        "<article><textarea>first</textarea><p>tail</p></article>"
    );

    let ops_ta = diff_blocks(&v1.snapshot(), &v2.snapshot(), &mut DiffScratch::new());
    assert_eq!(
        ops_ta,
        vec![PatchOp::SetText {
            slot: 0,
            text: "second".into(),
        }]
    );

    let ops_p = diff_blocks(&v2.snapshot(), &v3.snapshot(), &mut DiffScratch::new());
    assert_eq!(
        ops_p,
        vec![PatchOp::SetText {
            slot: 1,
            text: "tail2".into(),
        }]
    );
}

#[test]
fn dynamic_raw_and_template_change_materialize_non_empty_html() {
    let raw_a =
        view! { <article><header>"title"</header><p>{PreEscaped("<em>old</em>")}</p></article> };
    let raw_b =
        view! { <article><header>"title"</header><p>{PreEscaped("<em>new</em>")}</p></article> };
    let raw_ops = diff_blocks(
        &raw_a.snapshot(),
        &raw_b.snapshot(),
        &mut DiffScratch::new(),
    );
    assert_eq!(
        raw_ops,
        vec![PatchOp::FullSync {
            html: raw_b.render_to_string(),
        }]
    );

    let tpl_a = view! { <div>"before"</div> };
    let tpl_b = view! { <span>"after"</span> };
    let tpl_ops = diff_blocks(
        &tpl_a.snapshot(),
        &tpl_b.snapshot(),
        &mut DiffScratch::new(),
    );
    assert_eq!(
        tpl_ops,
        vec![PatchOp::FullSync {
            html: tpl_b.render_to_string(),
        }]
    );

    // Nested RawHtml change inside @if promotes to ReplaceBlock instead of FullSync inside PatchChild
    let nested_a = view! { <div>@if true { <p>{PreEscaped("<b>1</b>")}</p> }</div> };
    let nested_b = view! { <div>@if true { <p>{PreEscaped("<b>2</b>")}</p> }</div> };
    let nested_ops = diff_blocks(
        &nested_a.snapshot(),
        &nested_b.snapshot(),
        &mut DiffScratch::new(),
    );
    assert_eq!(
        nested_ops,
        vec![PatchOp::ReplaceBlock {
            slot: 0,
            html: "<p><!--kx:t--><b>2</b><!--/kx:t--></p>".into(),
        }]
    );
}

proptest! {
    #[test]
    fn prop_registry_dispatch_never_misdispatches_on_arbitrary_u64_keys(
        keys in prop::collection::vec(any::<u64>(), 2..12)
            .prop_map(|mut v| { v.sort_unstable(); v.dedup(); v })
            .prop_filter("at least 2 keys", |v| v.len() >= 2),
        target_idx_seed in any::<usize>(),
    ) {
        let target_idx = target_idx_seed % keys.len();
        let target_key = keys[target_idx];
        let keys_len = keys.len();
        let keys_slice = keys.as_slice();
        let mut rt = ScopedRuntime::new();
        with_runtime(&mut rt, || {
            let hit_key = signal(0u64);
            let hit_count = signal(0u32);
            let mut reg = EventRegistry::new();
            let v = view! {
                <div>
                    @for id in keys_slice key=*id {
                        <button on:click=move || {
                            hit_key.set(*id);
                            hit_count.update(|n| *n += 1);
                        }>{*id}</button>
                    }
                </div>
            };
            let mut buf = HtmlBuffer::new();
            let mut assets = AssetCollector::new();
            let mut sink = RenderSink::new(&mut buf, &mut assets).with_event_registry(&mut reg);
            v.render_to(&mut sink);
            let ids = extract_click_ids(buf.as_str());
            prop_assert_eq!(ids.len(), keys_len);
            let outcome = v.dispatch_event_in_registry(ids[target_idx], &Event::click(), &reg);
            prop_assert_eq!(outcome, DispatchOutcome::Handled);
            prop_assert_eq!(hit_count.get(), 1);
            prop_assert_eq!(hit_key.get(), target_key);
            Ok(())
        })?;
    }
}
