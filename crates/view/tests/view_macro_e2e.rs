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
        r#"<section class="hero" id="top" x-data="{ open: false }" @click.prevent="open = !open" :class="open ? 'open' : ''" data-role="hero" title="A &amp; &quot;B&quot;" data-active data-kx-s="0">"#
    ));
    assert!(html.contains("<h1>Hello &amp; Welcome</h1>"));
    assert!(html.contains("<p><!--kx:t-->&lt;script&gt;alert(1)&lt;/script&gt;<!--/kx:t--></p>"));
    assert!(html.contains(r#"<input type="text" disabled data-kx-s="2"><br></section>"#));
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
    assert!(html.contains(r#"<article class="card" data-title="Profile" data-kx-s="0">"#));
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
    assert!(
        ops.iter().any(
            |op| matches!(op, PatchOp::ReplaceBlock { slot: 0, html } if html.contains("Idle"))
        )
    );
    // Slot 1: @match branch changed -> ReplaceBlock
    assert!(
        ops.iter().any(
            |op| matches!(op, PatchOp::ReplaceBlock { slot: 1, html } if html.contains("ERR"))
        )
    );
    // Slot 2: @for keyed list -> KeyedList containing Remove(1), Insert(4), Move(3), and PatchItem(2)
    let keyed_ops = ops
        .iter()
        .find_map(|op| match op {
            PatchOp::KeyedList { slot: 2, ops } => Some(ops),
            _ => None,
        })
        .expect("expected keyed list patch on slot 2");

    assert!(
        keyed_ops
            .iter()
            .any(|op| matches!(op, KeyedPatchOp::Remove { key } if key.as_wire_string() == "1"))
    );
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

#[test]
fn rcdata_and_raw_text_elements_omit_comment_anchors() {
    let page_title = "Dashboard & Metrics";
    let bio = "Line 1 <tag>";
    let css = PreEscaped(".a > .b { color: red; }");
    let js = PreEscaped("window.x = 1 < 2;");
    let normal = "Visible";

    let v = view! {
        <div>
            <title>{page_title}</title>
            <textarea name="bio">{bio}</textarea>
            <style>{css}</style>
            <script>{js}</script>
            <p>{normal}</p>
        </div>
    };

    let html = v.render_to_string();
    assert!(html.contains(r#"<title data-kx-s="0">Dashboard &amp; Metrics</title>"#));
    assert!(html.contains(r#"<textarea name="bio" data-kx-s="1">Line 1 &lt;tag&gt;</textarea>"#));
    assert!(html.contains(r#"<style data-kx-s="2">.a > .b { color: red; }</style>"#));
    assert!(html.contains(r#"<script data-kx-s="3">window.x = 1 < 2;</script>"#));
    assert!(html.contains("<p><!--kx:t-->Visible<!--/kx:t--></p>"));

    let clean = v.render_to_clean_string();
    assert!(clean.contains("<title>Dashboard &amp; Metrics</title>"));
    assert!(clean.contains(r#"<textarea name="bio">Line 1 &lt;tag&gt;</textarea>"#));
    assert!(clean.contains("<style>.a > .b { color: red; }</style>"));
    assert!(clean.contains("<script>window.x = 1 < 2;</script>"));
    assert!(clean.contains("<p>Visible</p>"));
}

#[test]
fn html5_and_svg_elements_with_attributes_compile_and_render() {
    let v = view! {
        <section>
            <dialog open>
                <details open>
                    <summary>"More"</summary>
                    <fieldset>
                        <legend>"Form"</legend>
                        <select name="choice">
                            <optgroup label="G1">
                                <option value="a" selected>"A"</option>
                            </optgroup>
                        </select>
                        <datalist id="items"><option value="x"></option></datalist>
                        <output for="in" name="out">"42"</output>
                        <progress value="50" max="100"></progress>
                        <meter value="0.6" min="0" max="1" low="0.2" high="0.8" optimum="0.5"></meter>
                    </fieldset>
                </details>
            </dialog>
            <p>
                <time datetime="2026-12-12">"2026"</time>
                <mark>"hi"</mark>
                <kbd>"Ctrl+K"</kbd>
                <abbr title="HyperText">"HTML"</abbr>
            </p>
            <dl><dt>"Key"</dt><dd>"Val"</dd></dl>
            <figure>
                <picture>
                    <source srcset="/a.webp" type="image/webp">
                    <img src="/a.png" alt="a">
                </picture>
                <figcaption>"Cap"</figcaption>
            </figure>
            <table>
                <caption>"Data"</caption>
                <colgroup><col span="2"></colgroup>
                <thead><tr><th>"H"</th></tr></thead>
                <tbody><tr><td>"D"</td></tr></tbody>
                <tfoot><tr><td>"F"</td></tr></tfoot>
            </table>
            <template><slot name="x"></slot></template>
            <svg
                xmlns="http://www.w3.org/2000/svg"
                viewBox="0 0 24 24"
                preserveAspectRatio="xMidYMid meet"
                fill="none"
                stroke="currentColor"
                stroke-width="2"
                stroke-linecap="round"
                stroke-linejoin="round"
                stroke-dasharray="4 2"
                stroke-dashoffset="1"
                opacity="0.9"
                aria-hidden="true"
                data-icon="demo"
            >
                <defs>
                    <linearGradient id="grad" x1="0" y1="0" x2="1" y2="1">
                        <stop offset="0%" stop-color="#fff"></stop>
                    </linearGradient>
                    <clipPath id="clip"><rect x="0" y="0" width="24" height="24" rx="2" ry="2"></rect></clipPath>
                    <mask id="m"><circle cx="12" cy="12" r="10"></circle></mask>
                    <symbol id="sym" viewBox="0 0 10 10"><path d="M0 0L10 10"></path></symbol>
                </defs>
                <g transform="translate(1,1)">
                    <ellipse cx="12" cy="12" rx="8" ry="4"></ellipse>
                    <line x1="0" y1="0" x2="24" y2="24"></line>
                    <polyline points="0,0 10,10 20,0"></polyline>
                    <polygon points="0,10 10,0 20,10"></polygon>
                    <use href="#sym" x="0" y="0"></use>
                    <text x="2" y="10"><tspan dx="1">"Hi"</tspan></text>
                </g>
            </svg>
        </section>
    };

    let html = v.render_to_string();
    assert!(html.contains(r#"viewBox="0 0 24 24""#));
    assert!(html.contains(r#"preserveAspectRatio="xMidYMid meet""#));
    assert!(html.contains(r#"stroke-dasharray="4 2""#));
    assert!(html.contains("<linearGradient"));
    assert!(html.contains("<clipPath"));
    assert!(html.contains("<kbd>Ctrl+K</kbd>"));
}

#[test]
fn ergonomics_render_sink_borrowed_attr_spread_options_and_lazy() {
    let owned_bag = AttrBag::new().attr("data-owned", "1");
    let borrowed_bag = AttrBag::new().attr("data-borrowed", "2");
    let bag_ref: &AttrBag = &borrowed_bag;
    let opt_bag: Option<&AttrBag> = Some(bag_ref);

    let opt_str: Option<&str> = Some("id-1");
    let opt_string: Option<String> = Some("val-2".to_string());
    let s_inner = String::from("ref-3");
    let opt_string_ref: Option<&String> = Some(&s_inner);
    let owned_opt_for_ref: Option<String> = Some("title-4".to_string());
    let ref_to_opt: &Option<String> = &owned_opt_for_ref;
    let none_attr: Option<&str> = None;

    let some_text: Option<&str> = Some("hello");
    let none_text: Option<String> = None;
    let count: usize = 99;
    let raw = PreEscaped("<b>raw</b>");
    let lazy = Lazy::new(|sink: &mut RenderSink<'_>| {
        sink.render(view! { <em>"lazy"</em> });
    });

    let v = view! {
        <div
            id=opt_str
            title=ref_to_opt
            data-none=none_attr
            ..owned_bag
            ..bag_ref
            ..opt_bag
        >
            <input type="text" value=opt_string name=opt_string_ref>
            <span>{some_text}</span>
            <span>{none_text}</span>
            <span>{count}</span>
            <span>{raw}</span>
            <span>{lazy}</span>
        </div>
    };

    let mut buf = HtmlBuffer::new();
    let mut assets = AssetCollector::new();
    let mut sink = RenderSink::new(&mut buf, &mut assets);
    sink.render(&v);
    let html = buf.into_string();

    assert!(html.contains(r#"id="id-1""#));
    assert!(html.contains(r#"title="title-4""#));
    assert!(!html.contains("data-none"));
    assert!(html.contains(r#"data-owned="1""#));
    assert!(html.contains(r#"data-borrowed="2""#));
    assert!(html.contains(r#"value="val-2""#));
    assert!(html.contains(r#"name="ref-3""#));
    assert!(html.contains("<span><!--kx:t-->hello<!--/kx:t--></span>"));
    assert!(html.contains("<span><!--kx:t--><!--/kx:t--></span>"));
    assert!(html.contains("<span><!--kx:t-->99<!--/kx:t--></span>"));
    assert!(html.contains("<span><!--kx:t--><b>raw</b><!--/kx:t--></span>"));
    assert!(html.contains("<span><!--kx:t--><em>lazy</em><!--/kx:t--></span>"));

    // Verify snapshot works seamlessly with borrowed AttrBag and non-Copy Option<String> attributes
    let snap = v.snapshot();
    assert!(!snap.slots.is_empty());
}
