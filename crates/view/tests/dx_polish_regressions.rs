#![forbid(unsafe_code)]

use kxed_view::{
    block::DiffScratch,
    prelude::*,
    render::{DispatchOutcome, Event},
};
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

#[test]
fn meta_media_attribute_compiles_and_renders() {
    let media_dyn = "(prefers-color-scheme: light)";
    let v = view! {
        <head>
            <meta name="theme-color" media="(prefers-color-scheme: dark)" content="#0d1117" />
            <meta name="theme-color" media={media_dyn} content="#ffffff" />
        </head>
    };
    let clean = v.render_to_clean_string();
    assert_eq!(
        clean,
        r##"<head><meta name="theme-color" media="(prefers-color-scheme: dark)" content="#0d1117"><meta name="theme-color" media="(prefers-color-scheme: light)" content="#ffffff"></head>"##
    );
}

#[test]
fn link_as_attribute_not_misread_as_rust_cast() {
    let rel_var = "preload";
    let kind = "font";
    let v = view! {
        <head>
            <link rel="preload" as="image" href="/hero.webp" />
            <link as="style" rel="preload" href="/app.css" />
            <link rel={rel_var} as={kind} href="/inter.woff2" />
            <link rel=rel_var as="script" href="/app.js" />
            <div data-as="keep">"ok"</div>
        </head>
    };
    let clean = v.render_to_clean_string();
    assert_eq!(
        clean,
        concat!(
            r#"<head>"#,
            r#"<link rel="preload" as="image" href="/hero.webp">"#,
            r#"<link as="style" rel="preload" href="/app.css">"#,
            r#"<link rel="preload" as="font" href="/inter.woff2">"#,
            r#"<link rel="preload" as="script" href="/app.js">"#,
            r#"<div data-as="keep">ok</div>"#,
            r#"</head>"#,
        )
    );
}

#[test]
fn at_let_supports_patterns_types_scoping_shadowing_and_single_eval() {
    let eval_count = Arc::new(AtomicUsize::new(0));
    let eval_count_ref = Arc::clone(&eval_count);
    let clicks = Arc::new(AtomicUsize::new(0));
    let clicks_ref = Arc::clone(&clicks);
    let pair = ("alpha", 3usize);

    let v = view! {
        @let (name, count): (&str, usize) = pair;
        @let title = {
            eval_count_ref.fetch_add(1, SeqCst);
            format!("{name}:{count}")
        };
        @let is_small = count < 10;
        <section data-small={if is_small { "yes" } else { "no" }}>
            <h1>{title.clone()}</h1>
            <div>
                @let badge = "first";
                <span>{badge}</span>
            </div>
            <div>
                @let badge = "second";
                <span>{badge}</span>
            </div>
            @if is_small {
                @let delta = count + 1;
                <button on:click={
                    let c = Arc::clone(&clicks_ref);
                    move || {
                        c.fetch_add(delta, SeqCst);
                    }
                }>{delta}</button>
            }
        </section>
    };

    let clean = v.render_to_clean_string();
    assert_eq!(
        eval_count.load(SeqCst),
        1,
        "@let initializer must run once per SSR"
    );
    assert!(!clean.contains("<!--kx:"));
    assert!(clean.starts_with(
        r#"<section data-small="yes"><h1>alpha:3</h1><div><span>first</span></div><div><span>second</span></div><button data-kx-on-click=""#
    ));
    assert!(clean.ends_with(r#"">4</button></section>"#));

    let snap = v.snapshot();
    assert_eq!(snap.slots.len(), 5);
    assert_eq!(v.eval_slot(1), Some(DynamicSlot::Text("alpha:3".into())));
    assert_eq!(v.eval_slot(2), Some(DynamicSlot::Text("first".into())));
    assert_eq!(v.eval_slot(3), Some(DynamicSlot::Text("second".into())));

    let html = v.render_to_string();
    let ids = extract_click_ids(&html);
    assert_eq!(ids.len(), 1);
    assert_eq!(
        v.dispatch_event_checked(ids[0], &Event::click()),
        DispatchOutcome::Handled
    );
    assert_eq!(clicks.load(SeqCst), 4);
}

#[test]
fn unkeyed_at_for_renders_diffs_and_dispatches_events() {
    let clicks = Arc::new(AtomicUsize::new(0));

    fn render<'a>(items: &'a [&'a str], clicks: Arc<AtomicUsize>) -> impl View + 'a {
        view! {
            <ul>
                @for label in items {
                    <li>
                        <button on:click={
                            let c = Arc::clone(&clicks);
                            let len = label.len();
                            move || {
                                c.fetch_add(len, SeqCst);
                            }
                        }>{*label}</button>
                    </li>
                }
            </ul>
        }
    }

    let items1 = ["one", "two"];
    let v1 = render(&items1, Arc::clone(&clicks));
    let clean1 = v1.render_to_clean_string();
    assert!(!clean1.contains("<!--kx:"));
    assert!(clean1.starts_with(r#"<ul><li><button data-kx-on-click=""#));
    assert!(clean1.contains(r#"">one</button></li><li><button data-kx-on-click=""#));
    assert!(clean1.ends_with(r#"">two</button></li></ul>"#));

    let html1 = v1.render_to_string();
    let ids1 = extract_click_ids(&html1);
    assert_eq!(ids1.len(), 2);
    assert_eq!(
        v1.dispatch_event_checked(ids1[1], &Event::click()),
        DispatchOutcome::Handled
    );
    assert_eq!(clicks.load(SeqCst), 3);

    let s1 = v1.snapshot();
    let items2 = ["one", "THREE", "four"];
    let v2 = render(&items2, Arc::clone(&clicks));
    let s2 = v2.snapshot();

    let mut scratch = DiffScratch::default();
    let ops = diff_blocks(&s1, &s2, &mut scratch);
    assert!(
        !ops.is_empty(),
        "expected diff ops when unkeyed list changes"
    );

    let s3 = v2.snapshot();
    assert!(diff_blocks(&s2, &s3, &mut scratch).is_empty());
}

#[test]
fn sibling_components_keep_distinct_handlers_across_render_and_snapshot() {
    fn button(count: Arc<AtomicUsize>, step: usize) -> impl View {
        view! {
            <button on:click={
                let count = Arc::clone(&count);
                move || { count.fetch_add(step, SeqCst); }
            }>{step}</button>
        }
    }

    let count = Arc::new(AtomicUsize::new(0));
    let children = (
        button(Arc::clone(&count), 1),
        "<&",
        Some(button(Arc::clone(&count), 10)),
    );
    let page = view! { <main>{&children}</main> };
    let html = page.render_to_string();
    let ids = extract_click_ids(&html);
    assert_eq!(ids.len(), 2);
    assert_ne!(ids[0], ids[1]);
    assert!(html.contains("&lt;&amp;"));
    assert_eq!(html, page.render_to_string());
    assert_eq!(html, page.snapshot().materialize_html());
    for (id, expected) in ids.into_iter().zip([1, 11]) {
        assert_eq!(
            page.dispatch_event_checked(id, &Event::click()),
            DispatchOutcome::Handled
        );
        assert_eq!(count.load(SeqCst), expected);
    }
}

#[test]
fn captured_children_keep_their_event_scope_and_share_assets() {
    let mut buf = HtmlBuffer::new();
    let mut assets = AssetCollector::new();
    let mut registry = kxed_view::render::EventRegistry::default();
    let mut sink = RenderSink::new(&mut buf, &mut assets).with_event_registry(&mut registry);
    let child = view! { <button on:click={|| {}}>{42}</button> };
    let scoped = sink.with_dynamic_scope(7, |parent| {
        let captured = parent.without_anchors(|nested| {
            nested.capture(|inner| {
                inner.assets.push(Asset::InlineCss {
                    key: "button".into(),
                    css: "button { color: blue }".into(),
                });
                inner.render(&child);
            })
        });
        assert!(!captured.contains("<!--kx:"));
        parent.render(&child);
        captured
    });
    assert_eq!(assets.len(), 1);
    let html = buf.into_string();
    assert!(html.contains("<!--kx:"));
    assert_eq!(extract_click_ids(&html).len(), 1);
    assert_eq!(extract_click_ids(&html), extract_click_ids(&scoped));
    assert_ne!(
        extract_click_ids(&html),
        extract_click_ids(&child.render_to_string())
    );
}
