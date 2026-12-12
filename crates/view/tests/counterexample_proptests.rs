#![forbid(unsafe_code)]

use kxed_view::block::DiffScratch;
use kxed_view::prelude::*;
use kxed_view::render::Event;
use proptest::prelude::*;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering::SeqCst},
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
    fn prop_nested_event_dispatch_round_trip(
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
        let expected_ta_anchored = format!("<textarea data-kx-s=\"0\">{input}</textarea>");
        let input_ref = input.as_str();
        let direct = view! { <textarea>{input_ref}</textarea> };
        prop_assert_eq!(direct.render_to_string(), expected_ta_anchored.clone());
        prop_assert_eq!(direct.render_to_clean_string(), expected_ta.clone());

        let composed = view! { <textarea><Caption value={input_ref.to_owned()} /></textarea> };
        let composed_html = composed.render_to_string();
        prop_assert!(!composed_html.contains("<!--kx:"));
        prop_assert_eq!(composed_html, expected_ta_anchored.clone());
        let composed_mat = composed.snapshot().materialize_html();
        prop_assert!(!composed_mat.contains("<!--kx:"));
        prop_assert_eq!(composed_mat, expected_ta_anchored.clone());

        let deep = view! { <textarea><DeepWrap value={input_ref.to_owned()} depth={depth} /></textarea> };
        let deep_html = deep.render_to_string();
        prop_assert!(!deep_html.contains("<!--kx:"));
        prop_assert_eq!(deep_html, expected_ta_anchored.clone());
        let deep_mat = deep.snapshot().materialize_html();
        prop_assert!(!deep_mat.contains("<!--kx:"));
        prop_assert_eq!(deep_mat, expected_ta_anchored.clone());

        let child = view! { {input_ref} };
        let child_in_ta = view! { <textarea>{&child}</textarea> };
        let child_html = child_in_ta.render_to_string();
        prop_assert!(!child_html.contains("<!--kx:"));
        prop_assert_eq!(child_html, expected_ta_anchored);
        prop_assert_eq!(child_in_ta.render_to_clean_string(), expected_ta);

        let title_composed = view! { <title><Caption value={input_ref.to_owned()} /></title> };
        let title_html = title_composed.render_to_string();
        prop_assert!(!title_html.contains("<!--kx:"));
        prop_assert_eq!(title_html, format!("<title data-kx-s=\"0\">{input}</title>"));
        prop_assert_eq!(
            title_composed.render_to_clean_string(),
            format!("<title>{input}</title>")
        );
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
        let ids: Vec<u32> = html
            .split("data-kx-on-click=\"")
            .skip(1)
            .map(|s| s.split('"').next().unwrap().parse::<u32>().unwrap())
            .collect();
        assert_eq!(ids.len(), 1);
        let btn_id = ids[0];
        let clean = v.render_to_clean_string();
        assert!(!clean.contains("<!--kx:"));
        assert_eq!(
            clean,
            format!(
                r#"<div><p>KX_UNIQUE_LEAF</p><button data-kx-on-click="{btn_id}">inc</button></div>"#
            )
        );

        let snap = v.snapshot();
        assert_eq!(snap.slots.len(), 1);
        assert!(v.dispatch_event_handled(btn_id, &Event::click()));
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
    let PatchOp::KeyedList {
        slot: 0,
        ops: list_ops,
    } = &ops[0]
    else {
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
