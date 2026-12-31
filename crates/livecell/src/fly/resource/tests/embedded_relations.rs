use super::support::Notes;
use crate::fly::relation::RelationPages;
use crate::fly::resource::{
    ACTION_DELETE, ACTION_SELECT_RELATION, EmbeddedRelation, ResourceRoutes, ViewPage,
};
use crate::sdui::{Effect, LivecellRuntime, Viewer};
use serde_json::json;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

fn has_ui_extras(assets: &kxed_view::Assets) -> bool {
    assets.items().iter().any(|asset| {
        matches!(
            asset, crate::ViewAsset::Script { src, .. } if src.ends_with("/kxed-ui-extras.js")
        )
    })
}

#[tokio::test]
async fn embedded_tabs_declare_ui_extras_even_without_a_rendered_child_table() {
    let runtime = LivecellRuntime::default();
    for (path, with_tabs) in [("/plain/{id}", false), ("/projects/{id}", true)] {
        runtime
            .page(path, move || {
                let view = ViewPage::make(Notes::seed())
                    .without_edit()
                    .without_delete();
                if with_tabs {
                    view.relation(EmbeddedRelation::new("notes", "Notes", |_: u64| {
                        Notes::default()
                    }))
                    .relation(EmbeddedRelation::new(
                        "audit",
                        "Audit",
                        |_: u64| Notes::default(),
                    ))
                } else {
                    view
                }
            })
            .unwrap();
    }
    for (path, with_tabs) in [("/plain/1", false), ("/projects/1", true)] {
        let page = runtime
            .mount(path, None, Viewer::anonymous())
            .await
            .unwrap();
        assert!(page.html.contains("First note"), "{}", page.html);
        assert!(!page.html.contains("<table"), "{}", page.html);
        assert_eq!(page.html.contains("data-livecell-tabs"), with_tabs);
        assert_eq!(has_ui_extras(&page.view_assets), with_tabs, "{}", page.html);
    }
}

#[tokio::test]
async fn view_page_copyable_heading_renders_semantic_copy_button_and_aria_label() {
    let notes = Notes::seed();
    let runtime = LivecellRuntime::default();
    let copy_notes = notes.clone();
    runtime
        .page("/notes/{id}", move || {
            ViewPage::make(copy_notes.clone()).copyable()
        })
        .unwrap();
    let custom_notes = notes.clone();
    runtime
        .page("/custom/{id}", move || {
            ViewPage::make(custom_notes.clone()).copy_label("Copy note title")
        })
        .unwrap();

    let page = runtime
        .mount("/notes/1", None, Viewer::anonymous())
        .await
        .unwrap();
    let html = page.html.as_str();
    assert!(has_ui_extras(&page.view_assets), "{html}");
    assert!(html.contains("data-kxed-copy-button"), "{html}");
    assert!(html.contains("data-livecell-copy=\"First note\""), "{html}");
    assert!(html.contains("aria-label=\"Copy First note\""), "{html}");

    let custom = runtime
        .mount("/custom/1", None, Viewer::anonymous())
        .await
        .unwrap();
    assert!(
        custom.html.contains("aria-label=\"Copy note title\""),
        "{}",
        custom.html
    );

    // 404 错误页不渲染复制按钮。
    let missing = runtime
        .mount("/notes/999", None, Viewer::anonymous())
        .await
        .unwrap();
    assert!(
        !missing.html.contains("data-kxed-copy-button"),
        "{}",
        missing.html
    );
}

#[tokio::test]
async fn embedded_relations_lazy_load_sync_url_show_badges_and_allow_child_mutations() {
    let parent = Notes::seed();
    let primary_child = Notes::seed();
    let secondary_child = Notes::seed();
    let primary_builds = Arc::new(AtomicUsize::new(0));
    let secondary_builds = Arc::new(AtomicUsize::new(0));

    let runtime = LivecellRuntime::default();
    let p = parent.clone();
    let c1 = primary_child.clone();
    let c2 = secondary_child.clone();
    let b1 = primary_builds.clone();
    let b2 = secondary_builds.clone();

    runtime
        .page("/projects/{id}", move || {
            let c1_badge = c1.clone();
            let c1_factory = c1.clone();
            let c2_factory = c2.clone();
            let b1 = b1.clone();
            let b2 = b2.clone();
            ViewPage::with_routes(p.clone(), ResourceRoutes::new("/projects"))
                .relation(
                    EmbeddedRelation::with_routes(
                        "notes",
                        "Notes",
                        |owner: &u64| ResourceRoutes::new(format!("/projects/{owner}/notes")),
                        move |_owner: u64| {
                            b1.fetch_add(1, Ordering::Relaxed);
                            c1_factory.clone()
                        },
                    )
                    .badge_count(move |_owner, _viewer| {
                        let c1_badge = c1_badge.clone();
                        async move { Some(c1_badge.titles().len()) }
                    }),
                )
                .relation(
                    EmbeddedRelation::new("audit", "Audit", move |_owner: u64| {
                        b2.fetch_add(1, Ordering::Relaxed);
                        c2_factory.clone()
                    })
                    .badge(9),
                )
        })
        .unwrap();

    // 与独立路由 RelationPages 共存。
    let standalone_child = primary_child.clone();
    RelationPages::new(
        ResourceRoutes::new("/projects/{project}/notes"),
        "project",
        move |_owner: u64| standalone_child.clone(),
    )
    .register(&runtime)
    .unwrap();

    // 首次挂载只构造默认激活的第一个 Tab，不构造第二个 Tab。
    let mut view = runtime
        .test("/projects/1", Viewer::anonymous())
        .await
        .unwrap();
    assert_eq!(primary_builds.load(Ordering::Relaxed), 1);
    assert_eq!(secondary_builds.load(Ordering::Relaxed), 0);
    view.assert_see("data-kxed-embedded-relations=\"true\"")
        .assert_see("href=\"/projects/1?relation=notes\"")
        .assert_see("href=\"/projects/1?relation=audit\"")
        // 页签已经写明关联名称，不再另出标题。
        .assert_dont_see("kxed-view-relation-heading");
    let clean = crate::fly::strip_kx_anchors(view.html());
    assert!(
        clean.contains("data-kxed-relation-badge=\"notes\" data-variant=\"light\">2</span>"),
        "{clean}"
    );
    assert!(
        clean.contains("data-kxed-relation-badge=\"audit\" data-variant=\"light\">9</span>"),
        "{clean}"
    );

    // 在详情页内直接执行子表删除动作，不影响父记录，并实时刷新子表角标。
    let deleted = view.call(ACTION_DELETE, [json!("1")]).await.unwrap();
    assert_eq!(deleted.error, None);
    assert_eq!(primary_child.titles(), ["Second note"]);
    assert_eq!(parent.titles(), ["First note", "Second note"]);
    let clean = crate::fly::strip_kx_anchors(view.html());
    assert!(
        clean.contains("data-kxed-relation-badge=\"notes\" data-variant=\"light\">1</span>"),
        "{clean}"
    );

    // 切换到第二个 Tab：懒加载构造第二个子表，并同步 URL `?relation=audit`。
    let switched = view
        .call(ACTION_SELECT_RELATION, [json!("audit")])
        .await
        .unwrap();
    assert_eq!(switched.error, None);
    assert_eq!(secondary_builds.load(Ordering::Relaxed), 1);
    assert!(switched.effects.iter().any(|effect| matches!(
        effect,
        Effect::Navigate { url } if url == "/projects/1?relation=audit"
    )));

    // 通过 URL `?relation=audit` 直接进入时，只懒加载 audit，不构造 notes。
    primary_builds.store(0, Ordering::Relaxed);
    secondary_builds.store(0, Ordering::Relaxed);
    let direct = runtime
        .mount("/projects/1", Some("relation=audit"), Viewer::anonymous())
        .await
        .unwrap();
    assert_eq!(primary_builds.load(Ordering::Relaxed), 0);
    assert_eq!(secondary_builds.load(Ordering::Relaxed), 1);
    assert!(
        direct.html.contains("data-kxed-relation-panel=\"audit\""),
        "{}",
        direct.html
    );

    // 独立路由 RelationPages 依然正常工作。
    let standalone = runtime
        .mount("/projects/1/notes", None, Viewer::anonymous())
        .await
        .unwrap();
    assert!(standalone.html.contains("Second note"));
}

#[tokio::test]
async fn embedded_table_pagination_links_keep_the_relation_tab_on_every_page() {
    let child = Notes::seed();
    let runtime = LivecellRuntime::default();
    let c = child.clone();
    runtime
        .page("/projects/{id}", move || {
            let c = c.clone();
            ViewPage::with_routes(Notes::seed(), ResourceRoutes::new("/projects"))
                .relation(EmbeddedRelation::new("first", "First", |_: u64| {
                    Notes::seed()
                }))
                .relation(EmbeddedRelation::new("audit", "Audit", move |_: u64| {
                    c.clone()
                }))
        })
        .unwrap();
    let page = runtime
        .mount(
            "/projects/1",
            Some("relation=audit&notes_per_page=1&notes_page=2"),
            Viewer::anonymous(),
        )
        .await
        .unwrap();
    for href in [
        "/projects/1?relation=audit&amp;notes_per_page=1\"",
        "/projects/1?relation=audit&amp;notes_per_page=1&amp;notes_page=2\"",
    ] {
        assert!(page.html.contains(href), "{href}\n{}", page.html);
    }
}
