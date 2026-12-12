#![forbid(unsafe_code)]

use kxed_view::block::DiffScratch;
use kxed_view::prelude::*;
use kxed_view::reactive::MountOp;
use kxed_view::render::Event;

#[test]
fn static_ssr_escapes_void_bool_alpine_and_attr_spread() {
    let extra = AttrBag::new()
        .attr("data-role", "hero")
        .attr("title", "A & \"B\"")
        .bool_attr("data-active", true);
    let is_disabled = true;
    let subtitle = "<script>alert(1)</script>";

    let v = view! {
        <section
            class="hero"
            id="top"
            x-data="{ open: false }"
            @click.prevent="open = !open"
            :class="open ? 'open' : ''"
            ..extra
        >
            <h1>"Hello & Welcome"</h1>
            <p>{subtitle}</p>
            <input type="text" disabled={is_disabled}>
            <br>
        </section>
    };

    let html = v.render_to_string();
    assert!(html.starts_with(
        r#"<section class="hero" id="top" x-data="{ open: false }" @click.prevent="open = !open" :class="open ? 'open' : ''" data-role="hero" title="A &amp; &quot;B&quot;" data-active>"#
    ));
    assert!(html.contains("<h1>Hello &amp; Welcome</h1>"));
    assert!(html.contains("<p><!--kx:t-->&lt;script&gt;alert(1)&lt;/script&gt;<!--/kx:t--></p>"));
    assert!(html.contains(r#"<input type="text" disabled><br></section>"#));
    assert!(v.template_id().is_js_safe());
    assert_ne!(v.template_id().0, 0);
}

#[derive(Default)]
struct CardProps<'a> {
    title: String,
    header: Option<BoxView<'a>>,
    children: Option<BoxView<'a>>,
}

#[allow(non_snake_case)]
fn Card<'a>(props: CardProps<'a>) -> impl View + 'a {
    let CardProps {
        title,
        header,
        children,
    } = props;
    let header_html = header
        .as_ref()
        .map(|h| h.render_to_string())
        .unwrap_or_default();
    let body_html = children
        .as_ref()
        .map(|c| c.render_to_string())
        .unwrap_or_default();
    view! {
        <article class="card" data-title={title.clone()}>
            <header>{header_html.clone()}</header>
            <div class="body">{body_html.clone()}</div>
        </article>
    }
}

#[test]
fn component_with_named_slot_and_children_renders_and_snapshots() {
    let v = view! {
        <main>
            <Card title="Profile">
                <slot:header><h2>"Top"</h2></slot:header>
                <p>"Body"</p>
            </Card>
        </main>
    };

    let html = v.render_to_string();
    assert!(html.contains(r#"<article class="card" data-title="Profile">"#));
    assert!(html.contains("&lt;h2&gt;Top&lt;/h2&gt;"));
    assert!(html.contains("&lt;p&gt;Body&lt;/p&gt;"));

    let snap = v.snapshot();
    assert_eq!(snap.slots.len(), 1);
    assert!(matches!(snap.slots[0], DynamicSlot::Component { .. }));
}

struct Row {
    id: u64,
    name: String,
}

enum Status {
    Ok,
    Err,
}

struct BoardState {
    show_banner: bool,
    status: Status,
    rows: Vec<Row>,
}

impl BoardState {
    fn render_view(&self) -> impl View + '_ {
        view! {
            <main id="board">
                @if self.show_banner {
                    <p class="banner">"Ready"</p>
                } else {
                    <p class="banner">"Idle"</p>
                }
                @match self.status {
                    Status::Ok => { <span class="badge">"OK"</span> },
                    Status::Err => { <span class="badge">"ERR"</span> },
                }
                <ul>
                    @for row in &self.rows key=row.id {
                        <li>{&row.name}</li>
                    }
                </ul>
            </main>
        }
    }
}

#[test]
fn self_snapshot_and_keyed_list_diff_produce_minimal_patches() {
    let mut state = BoardState {
        show_banner: true,
        status: Status::Ok,
        rows: vec![
            Row {
                id: 1,
                name: "Alpha".into(),
            },
            Row {
                id: 2,
                name: "Beta".into(),
            },
            Row {
                id: 3,
                name: "Gamma".into(),
            },
        ],
    };

    let v1 = state.render_view();
    let html1 = v1.render_to_string();
    assert!(html1.contains("<p class=\"banner\">Ready</p>"));
    assert!(html1.contains("<span class=\"badge\">OK</span>"));
    assert!(html1.contains("<!--kx:k:1--><li><!--kx:t-->Alpha<!--/kx:t--></li><!--/kx:k:1-->"));
    let snap1 = v1.snapshot();
    drop(v1);

    // Reorder (3 moved to front), mutate row 2, remove row 1, insert row 4, toggle branch & match.
    state.show_banner = false;
    state.status = Status::Err;
    state.rows = vec![
        Row {
            id: 3,
            name: "Gamma".into(),
        },
        Row {
            id: 2,
            name: "Beta!".into(),
        },
        Row {
            id: 4,
            name: "Delta".into(),
        },
    ];

    let v2 = state.render_view();
    let snap2 = v2.snapshot();

    let mut scratch = DiffScratch::new();
    let ops = diff_blocks(&snap1, &snap2, &mut scratch);

    // Slot 0: @if branch changed -> ReplaceBlock
    assert!(ops
        .iter()
        .any(|op| matches!(op, PatchOp::ReplaceBlock { slot: 0, html } if html.contains("Idle"))));
    // Slot 1: @match branch changed -> ReplaceBlock
    assert!(ops
        .iter()
        .any(|op| matches!(op, PatchOp::ReplaceBlock { slot: 1, html } if html.contains("ERR"))));
    // Slot 2: @for keyed list -> KeyedList containing Remove(1), Insert(4), Move(3), and PatchItem(2)
    let keyed_ops = ops
        .iter()
        .find_map(|op| match op {
            PatchOp::KeyedList { slot: 2, ops } => Some(ops),
            _ => None,
        })
        .expect("expected keyed list patch on slot 2");

    assert!(keyed_ops
        .iter()
        .any(|op| matches!(op, KeyedPatchOp::Remove { key } if key.as_wire_string() == "1")));
    assert!(keyed_ops.iter().any(|op| matches!(
        op,
        KeyedPatchOp::InsertBefore { key, html, .. }
            if key.as_wire_string() == "4" && html.contains("Delta")
    )));
    assert!(keyed_ops.iter().any(|op| matches!(
        op,
        KeyedPatchOp::Patch { key, ops }
            if key.as_wire_string() == "2"
                && ops.iter().any(|inner| matches!(inner, PatchOp::SetText { slot: 0, text } if text == "Beta!"))
    )));
}

fn counter_view(count: Signal<i32>, doubled: Memo<i32>) -> impl View {
    view! {
        <div class="counter">
            <span id="count">{count.get()}</span>
            <span id="doubled">{doubled.get()}</span>
            <button on:click=move || count.update(|n| *n += 1)>"增加"</button>
        </div>
    }
}

#[test]
fn reactive_counter_signal_memo_and_event_dispatch() {
    let mut rt = ScopedRuntime::new();

    with_runtime(&mut rt, || {
        let count = signal(1_i32);
        let doubled = memo(move || count.get() * 2);

        let v = counter_view(count, doubled);

        let initial_html = v.render_to_string();
        assert!(initial_html.contains(r#"<span id="count"><!--kx:t-->1<!--/kx:t--></span>"#));
        assert!(initial_html.contains(r#"<span id="doubled"><!--kx:t-->2<!--/kx:t--></span>"#));
        assert!(initial_html.contains(r#"<button data-kx-on-click="0">增加</button>"#));

        // Mount reactive effects for node 0 (count) and node 1 (doubled)
        effect(move || {
            let val = count.get().to_string();
            kxed_view::emit_op(MountOp::SetText {
                node_id: 0,
                text: val,
            });
        });
        effect(move || {
            let val = doubled.get().to_string();
            kxed_view::emit_op(MountOp::SetText {
                node_id: 1,
                text: val,
            });
        });

        // Dispatch click event inside batch to collect coalesced fine-grained ops
        let ((), mount_batch) = batch(|| {
            v.dispatch_event(0, &Event::click());
        });
        assert_eq!(count.get(), 2);
        assert_eq!(doubled.get(), 4);

        let updated_html = v.render_to_string();
        assert!(updated_html.contains(r#"<span id="count"><!--kx:t-->2<!--/kx:t--></span>"#));
        assert!(updated_html.contains(r#"<span id="doubled"><!--kx:t-->4<!--/kx:t--></span>"#));

        assert!(mount_batch.ops.contains(&MountOp::SetText {
            node_id: 0,
            text: "2".into(),
        }));
        assert!(mount_batch.ops.contains(&MountOp::SetText {
            node_id: 1,
            text: "4".into(),
        }));
    });
}

#[test]
fn global_attributes_compile_and_invalid_attributes_fail_to_compile() {
    let valid = view! {
        <div id="ok" class="box" title="tip" tabindex="0" role="region" lang="zh-CN">
            <a href="https://example.com" target="_blank" rel="noopener">"Link"</a>
        </div>
    };
    let html = valid.render_to_string();
    assert!(html.contains(r#"href="https://example.com""#));
    assert!(html.contains(r#"lang="zh-CN""#));

    let t = trybuild::TestCases::new();
    t.compile_fail("tests/ui/invalid_attr_on_div.rs");
    t.compile_fail("tests/ui/unsafe_javascript_url.rs");
}
