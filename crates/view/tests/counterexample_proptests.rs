#![forbid(unsafe_code)]

use kxed_view::block::DiffScratch;
use kxed_view::prelude::*;
use kxed_view::render::Event;
use proptest::prelude::*;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{
    atomic::{AtomicUsize, Ordering::SeqCst},
    Arc,
};

#[derive(Default)]
struct CaptionProps {
    value: String,
}

#[allow(non_snake_case)]
fn Caption(props: CaptionProps) -> impl View {
    view! { {props.value.as_str()} }
}

#[derive(Default)]
struct DeepWrapProps {
    value: String,
    depth: u8,
}

#[allow(non_snake_case)]
fn DeepWrap(props: DeepWrapProps) -> impl View {
    let inner = props.value.clone();
    view! {
        @if props.depth > 0 {
            <Caption value={inner.clone()} />
        } else {
            {props.value.as_str()}
        }
    }
}

#[derive(Clone, Copy)]
enum BranchKind {
    Plain,
    NestedIf,
    NestedMatch,
    NestedFor,
    OuterAndInner,
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 128, failure_persistence: None, ..ProptestConfig::default() })]

    /// [反例 2] 嵌套 @if / @match / @for 及多按钮同模板场景下的事件派发一致性。
    #[test]
    fn prop_nested_event_dispatch_roundtrip(
        initial in 0..1000_i32,
        clicks in 1..24_usize,
        kind_idx in 0..5_usize,
    ) {
        let kind = match kind_idx {
            0 => BranchKind::Plain,
            1 => BranchKind::NestedIf,
            2 => BranchKind::NestedMatch,
            3 => BranchKind::NestedFor,
            _ => BranchKind::OuterAndInner,
        };
        let mut rt = ScopedRuntime::new();
        let actual = with_runtime(&mut rt, || {
            let val = signal(initial);
            let items = [1u64];
            let plain = view! { <button on:click=move || val.update(|n| *n += 1)>"go"</button> };
            let nested_if = view! {
                <div>@if true { <button on:click=move || val.update(|n| *n += 1)>"go"</button> }</div>
            };
            let nested_match = view! {
                <div>
                    @match Some(1u8) {
                        Some(_) => { <button on:click=move || val.update(|n| *n += 1)>"go"</button> },
                        None => { <span>"none"</span> },
                    }
                </div>
            };
            let nested_for = view! {
                <div>
                    @for id in &items key=*id {
                        @if true {
                            <button on:click=move || val.update(|n| *n += 1)>"go"</button>
                        }
                    }
                </div>
            };
            let outer_and_inner = view! {
                <div>
                    <button on:click=move || val.update(|n| *n += 100)>"outer"</button>
                    @if true {
                        <button on:click=move || val.update(|n| *n += 1)>"inner"</button>
                    }
                </div>
            };
            let v: &dyn View = match kind {
                BranchKind::Plain => &plain,
                BranchKind::NestedIf => &nested_if,
                BranchKind::NestedMatch => &nested_match,
                BranchKind::NestedFor => &nested_for,
                BranchKind::OuterAndInner => &outer_and_inner,
            };
            let html = v.render_to_string();
            // 取最后一个按钮的事件 ID（对于 OuterAndInner 即内层 +1 按钮）
            let id: u32 = html
                .split("data-kx-on-click=\"")
                .last()
                .unwrap()
                .split('"')
                .next()
                .unwrap()
                .parse()
                .unwrap();
            for _ in 0..clicks {
                v.dispatch_event(id, &Event::click());
            }
            val.get()
        });
        prop_assert_eq!(actual, initial + clicks as i32);
    }

    /// [反例 3] `<textarea>` / `<title>` 嵌套子组件与动态子节点零 `<!--kx:*-->` 泄漏。
    #[test]
    fn prop_textarea_nested_component_zero_anchor_leak(
        input in "[a-z0-9 ]{1,30}",
        depth in 0u8..3,
    ) {
        let expected_ta = format!("<textarea>{input}</textarea>");
        let input_ref = input.as_str();
        let direct = view! { <textarea>{input_ref}</textarea> };
        prop_assert_eq!(direct.render_to_string(), expected_ta.clone());

        let composed = view! { <textarea><Caption value={input_ref.to_owned()} /></textarea> };
        let composed_html = composed.render_to_string();
        prop_assert!(!composed_html.contains("<!--kx:"));
        prop_assert_eq!(composed_html, expected_ta.clone());
        let composed_mat = composed.snapshot().materialize_html();
        prop_assert!(!composed_mat.contains("<!--kx:"));
        prop_assert_eq!(composed_mat, expected_ta.clone());

        let deep = view! { <textarea><DeepWrap value={input_ref.to_owned()} depth={depth} /></textarea> };
        let deep_html = deep.render_to_string();
        prop_assert!(!deep_html.contains("<!--kx:"));
        prop_assert_eq!(deep_html, expected_ta.clone());
        let deep_mat = deep.snapshot().materialize_html();
        prop_assert!(!deep_mat.contains("<!--kx:"));
        prop_assert_eq!(deep_mat, expected_ta.clone());

        let child = view! { {input_ref} };
        let child_in_ta = view! { <textarea>{&child}</textarea> };
        let child_html = child_in_ta.render_to_string();
        prop_assert!(!child_html.contains("<!--kx:"));
        prop_assert_eq!(child_html, expected_ta);

        let title_composed = view! { <title><Caption value={input_ref.to_owned()} /></title> };
        let title_html = title_composed.render_to_string();
        prop_assert!(!title_html.contains("<!--kx:"));
        prop_assert_eq!(title_html, format!("<title>{input}</title>"));
    }
}

/// [反例 4] 精确复现 check.rs 中 Memo panic 恢复场景。
#[test]
fn memo_panic_recovery_exact_repro() {
    let mut rt = ScopedRuntime::new();
    let log = Arc::new(AtomicUsize::new(0));
    let obs = Arc::clone(&log);
    let s = with_runtime(&mut rt, || {
        let s = signal(1usize);
        let m = memo(move || {
            let n = s.get();
            if n == 2 {
                panic!("failed at 2");
            }
            n * 2
        });
        effect(move || obs.store(m.get(), SeqCst));
        s
    });
    assert_eq!(log.load(SeqCst), 2);
    assert!(catch_unwind(AssertUnwindSafe(|| with_runtime(&mut rt, || s.set(2)))).is_err());
    with_runtime(&mut rt, || s.set(3));
    assert_eq!(log.load(SeqCst), 6);
}

/// 验证 5 层嵌套 `@if` 线性展开后的 SSR、Snapshot 与事件派发全部正确。
#[test]
fn five_level_nested_if_ssr_snapshot_and_dispatch() {
    let mut rt = ScopedRuntime::new();
    with_runtime(&mut rt, || {
        let count = signal(0i32);
        let v = view! {
            <div>
                @if true {
                    @if true {
                        @if true {
                            @if true {
                                @if true {
                                    <p>"KX_UNIQUE_LEAF"</p>
                                    <button on:click=move || count.update(|n| *n += 1)>"inc"</button>
                                }
                            }
                        }
                    }
                }
            </div>
        };
        let html = v.render_to_string();
        assert!(html.contains("<p>KX_UNIQUE_LEAF</p>"));
        assert!(html.contains(r#"<button data-kx-on-click="0">inc</button>"#));
        let clean = v.render_to_clean_string();
        assert!(!clean.contains("<!--kx:"));
        assert_eq!(
            clean,
            r#"<div><p>KX_UNIQUE_LEAF</p><button data-kx-on-click="0">inc</button></div>"#
        );

        let snap = v.snapshot();
        assert_eq!(snap.slots.len(), 1);
        v.dispatch_event(0, &Event::click());
        assert_eq!(count.get(), 1);
    });
}

/// 验证惰性 KeyedItemSnapshot 在单行字段修改与新增行插入时产出精确 PatchOp。
#[test]
fn lazy_keyed_snapshot_diff_patches_and_inserts_accurately() {
    #[derive(Clone)]
    struct Row {
        id: u64,
        name: String,
        status: String,
    }
    fn table(rows: &[Row]) -> impl View + '_ {
        view! {
            <table><tbody>
                @for row in rows key=row.id {
                    <tr data-id={row.id}><td>{row.id}</td><td>{&row.name}</td><td>{&row.status}</td></tr>
                }
            </tbody></table>
        }
    }

    let r1 = vec![
        Row {
            id: 1,
            name: "A & B".into(),
            status: "ready".into(),
        },
        Row {
            id: 2,
            name: "C".into(),
            status: "ready".into(),
        },
    ];
    let r2 = vec![
        Row {
            id: 1,
            name: "A & B".into(),
            status: "done".into(),
        },
        Row {
            id: 2,
            name: "C".into(),
            status: "ready".into(),
        },
        Row {
            id: 3,
            name: "New <Row>".into(),
            status: "init".into(),
        },
    ];

    let s1 = table(&r1).snapshot();
    let s2 = table(&r2).snapshot();
    let mut scratch = DiffScratch::new();
    let ops = diff_blocks(&s1, &s2, &mut scratch);
    let PatchOp::KeyedList { slot: 0, ops: list_ops } = &ops[0] else {
        panic!("expected KeyedList op");
    };
    assert!(list_ops.iter().any(|op| matches!(
        op,
        KeyedPatchOp::Patch { key, ops }
            if *key == ListKey::UInt(1)
                && ops.iter().any(|p| matches!(p, PatchOp::SetText { slot: 3, text } if text == "done"))
    )));
    assert!(list_ops.iter().any(|op| matches!(
        op,
        KeyedPatchOp::InsertBefore { key, html, .. }
            if *key == ListKey::UInt(3)
                && html.contains(r#"<tr data-id="3" data-kx-s="0">"#)
                && html.contains("New &lt;Row&gt;")
    )));
}

fn extract_click_ids(html: &str) -> Vec<u32> {
    html.split("data-kx-on-click=\"")
        .skip(1)
        .map(|s| s.split('"').next().unwrap().parse::<u32>().unwrap())
        .collect()
}

/// 精确复现 `KXED-VIEW-90e35da02.md` P0 多行 `@for` 事件重复派发反例。
#[test]
fn multi_row_for_event_dispatch_hits_exact_row_only() {
    let mut rt = ScopedRuntime::new();
    with_runtime(&mut rt, || {
        let count = signal(0u64);
        let rows = [1u64, 2, 4];
        let v = view! {
            <section>
                @for id in &rows key=*id {
                    <button on:click=move || count.update(|n| *n += *id)>{*id}</button>
                }
            </section>
        };
        let html = v.render_to_string();
        let ids = extract_click_ids(&html);
        assert_eq!(ids.len(), 3);
        assert_ne!(ids[0], ids[1]);
        assert_ne!(ids[1], ids[2]);
        assert_ne!(ids[0], ids[2]);

        assert!(v.dispatch_event_handled(ids[1], &Event::click()));
        assert_eq!(count.get(), 2);

        assert!(v.dispatch_event_handled(ids[0], &Event::click()));
        assert_eq!(count.get(), 3);

        assert!(v.dispatch_event_handled(ids[2], &Event::click()));
        assert_eq!(count.get(), 7);
    });
}

#[derive(Default)]
struct RowButtonProps {
    weight: u64,
    hits: Option<Arc<AtomicUsize>>,
}

#[allow(non_snake_case)]
fn RowButton(props: RowButtonProps) -> impl View {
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

/// 覆盖嵌套 `@for`、同键多列表以及多组件实例的事件隔离，以及 `InsertBefore` 物化事件 ID 一致性。
#[test]
fn nested_for_sibling_lists_and_components_isolate_events() {
    let hits = Arc::new(AtomicUsize::new(0));
    let left = [1u64, 2];
    let right = [1u64, 2];
    let h1 = Arc::clone(&hits);
    let h2 = Arc::clone(&hits);
    let h3 = Arc::clone(&hits);
    let h4 = Arc::clone(&hits);

    let v = view! {
        <div>
            <section>
                @for id in &left key=*id {
                    <button on:click={
                        let h = Arc::clone(&h1);
                        move || { h.fetch_add(*id as usize, SeqCst); }
                    }>{*id}</button>
                }
            </section>
            <section>
                @for id in &right key=*id {
                    <button on:click={
                        let h = Arc::clone(&h2);
                        move || { h.fetch_add((*id as usize) * 100, SeqCst); }
                    }>{*id}</button>
                }
            </section>
            <RowButton weight={1000u64} hits={Some(Arc::clone(&h3))} />
            <RowButton weight={10000u64} hits={Some(Arc::clone(&h4))} />
        </div>
    };
    let ids = extract_click_ids(&v.render_to_string());
    assert_eq!(ids.len(), 6);
    let unique: std::collections::HashSet<u32> = ids.iter().copied().collect();
    assert_eq!(unique.len(), 6);

    assert!(v.dispatch_event_handled(ids[3], &Event::click()));
    assert_eq!(hits.load(SeqCst), 200);

    assert!(v.dispatch_event_handled(ids[5], &Event::click()));
    assert_eq!(hits.load(SeqCst), 10200);

    // 验证 InsertBefore 物化的新行 HTML 事件 ID 与 SSR 严格一致
    fn make_list<'a>(rows: &'a [u64], hit_new: &Arc<AtomicUsize>) -> impl View + 'a {
        let hit_ref = Arc::clone(hit_new);
        view! {
            <ul>
                @for id in rows key=*id {
                    <li><button on:click={
                        let h = Arc::clone(&hit_ref);
                        move || { h.fetch_add(*id as usize, SeqCst); }
                    }>{*id}</button></li>
                }
            </ul>
        }
    }
    let rows_old = [1u64, 2];
    let rows_new = [1u64, 2, 9];
    let hit_new = Arc::new(AtomicUsize::new(0));
    let old_v = make_list(&rows_old, &hit_new);
    let new_v = make_list(&rows_new, &hit_new);
    let ops = diff_blocks(&old_v.snapshot(), &new_v.snapshot(), &mut DiffScratch::new());
    let PatchOp::KeyedList { ops: list_ops, .. } = &ops[0] else {
        panic!("expected KeyedList");
    };
    let inserted_html = list_ops
        .iter()
        .find_map(|op| match op {
            KeyedPatchOp::InsertBefore {
                key: ListKey::UInt(9),
                html,
                ..
            } => Some(html.as_str()),
            _ => None,
        })
        .expect("expected InsertBefore for key 9");
    let inserted_id = extract_click_ids(inserted_html)[0];
    let ssr_ids = extract_click_ids(&new_v.render_to_string());
    assert_eq!(inserted_id, ssr_ids[2]);
    assert!(new_v.dispatch_event_handled(inserted_id, &Event::click()));
    assert_eq!(hit_new.load(SeqCst), 9);
}

/// 覆盖报告中全部 P1 视图核反例：SetText 纯文本、动态属性锚点、textarea 物化与大整数 ListKey。
#[test]
fn report_p1_contracts_escaped_attr_textarea_and_large_key() {
    // 1. SetText 必须是原始未转义纯文本，materialize_html 负责 HTML 转义
    let a = view! { <p>{"A"}</p> };
    let b = view! { <p>{"C & D <E>"}</p> };
    let ops = diff_blocks(&a.snapshot(), &b.snapshot(), &mut DiffScratch::new());
    assert_eq!(
        ops,
        vec![PatchOp::SetText {
            slot: 0,
            text: "C & D <E>".to_owned(),
        }]
    );
    assert_eq!(
        b.snapshot().materialize_html(),
        "<p><!--kx:t-->C &amp; D &lt;E&gt;<!--/kx:t--></p>"
    );

    // 2. 同元素动态属性 + 动态文本：SSR 发射 data-kx-s="0"，clean SSR 无锚点
    let p1 = view! { <p title={"abc"}>{"first"}</p> };
    let p2 = view! { <p title={"new"}>{"second"}</p> };
    assert_eq!(
        p1.render_to_string(),
        r#"<p title="abc" data-kx-s="0"><!--kx:t-->first<!--/kx:t--></p>"#
    );
    assert_eq!(p1.render_to_clean_string(), r#"<p title="abc">first</p>"#);
    let attr_ops = diff_blocks(&p1.snapshot(), &p2.snapshot(), &mut DiffScratch::new());
    assert_eq!(
        attr_ops,
        vec![
            PatchOp::SetAttr {
                slot: 0,
                name: "title".to_owned(),
                value: "new".to_owned(),
                force: false,
            },
            PatchOp::SetText {
                slot: 1,
                text: "second".to_owned(),
            },
        ]
    );

    // 3. 超出 JS 安全整数范围的 ListKey 在 JSON 帧中编码为 Str，在 postcard 二进制帧中保持精确整型
    fn make_rows<'a>(rows: &'a [(u64, &'a str)]) -> impl View + 'a {
        view! { <ul>@for row in rows key=row.0 { <li>{row.1}</li> }</ul> }
    }
    let big_key = 9_007_199_254_740_993u64;
    let old_rows = [(1u64, "AAA")];
    let new_rows = [(1u64, "AAA"), (big_key, "big")];
    let ops = diff_blocks(
        &make_rows(&old_rows).snapshot(),
        &make_rows(&new_rows).snapshot(),
        &mut DiffScratch::new(),
    );
    let frame = JsonPatchFrame {
        base_seq: 0,
        next_seq: 1,
        templates: vec![],
        ops,
    };
    let json = String::from_utf8(frame.to_json_bytes().unwrap()).unwrap();
    assert!(json.contains(r#"{"Str":"9007199254740993"}"#), "{json}");
    assert!(!json.contains(r#"{"UInt":9007199254740993}"#), "{json}");

    let bin = frame.into_binary();
    let encoded = bin.to_postcard_bytes().unwrap();
    let decoded = BinaryPatchFrame::from_postcard_bytes(&encoded).unwrap();
    assert_eq!(decoded, bin);
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 128, failure_persistence: None, ..ProptestConfig::default() })]

    /// 随机行数、随机目标行，经历插入、重排、删除与重新挂载后，点击只命中目标行 1 次，失效行 0 次。
    #[test]
    fn prop_keyed_for_event_dispatch_across_mutations(
        keys in prop::collection::hash_set(1u64..100_000, 2..16),
        target_pick in 0usize..16,
        rotate_by in 0usize..16,
        extra_key in 100_001u64..200_000,
    ) {
        let initial_keys: Vec<u64> = keys.into_iter().collect();
        let target_idx = target_pick % initial_keys.len();
        let target_key = initial_keys[target_idx];

        fn run_view<'a>(
            rows: &'a [u64],
            hits: &Arc<std::sync::Mutex<Vec<u64>>>,
        ) -> impl View + 'a {
            let hits_ref = Arc::clone(hits);
            view! {
                <ul>
                    @for &k in rows key=k {
                        <li>
                            <button on:click={
                                let h = Arc::clone(&hits_ref);
                                move || { h.lock().unwrap().push(k); }
                            }>{k}</button>
                        </li>
                    }
                </ul>
            }
        }

        // 1. 初始渲染并提取目标行按钮 ID
        let hits = Arc::new(std::sync::Mutex::new(Vec::<u64>::new()));
        let v_init = run_view(&initial_keys, &hits);
        let ids_init = extract_click_ids(&v_init.render_to_string());
        prop_assert_eq!(ids_init.len(), initial_keys.len());
        let unique_ids: std::collections::HashSet<u32> = ids_init.iter().copied().collect();
        prop_assert_eq!(unique_ids.len(), initial_keys.len());

        let target_id = ids_init[target_idx];
        prop_assert!(v_init.dispatch_event_handled(target_id, &Event::click()));
        prop_assert_eq!(hits.lock().unwrap().clone(), vec![target_key]);

        // 2. 插入新行 + 重排 + 重新挂载后，使用原 target_id 仍只命中 target_key 1 次
        let mut mutated = initial_keys.clone();
        mutated.insert(0, extra_key);
        let shift = rotate_by % mutated.len();
        mutated.rotate_left(shift);
        hits.lock().unwrap().clear();
        let v_mut = run_view(&mutated, &hits);
        prop_assert!(v_mut.dispatch_event_handled(target_id, &Event::click()));
        prop_assert_eq!(hits.lock().unwrap().clone(), vec![target_key]);
        drop(v_mut);

        // 3. 删除目标行并重新挂载后，使用失效 target_id 必须返回 false 且执行 0 次
        mutated.retain(|&k| k != target_key);
        hits.lock().unwrap().clear();
        let v_deleted = run_view(&mutated, &hits);
        prop_assert!(!v_deleted.dispatch_event_handled(target_id, &Event::click()));
        prop_assert!(hits.lock().unwrap().is_empty());
    }
}
