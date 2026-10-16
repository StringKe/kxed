//! 失败页的出路：列表终局失败回上一级，表格读取失败就地重试，详情与编辑出错时页头保留资源上下文、
//! 状态标题只在结果页出现，关联页的父记录无效时回父资源列表。

use super::pages::runtime_for;
use super::support::Notes;
use super::{call, message};
use crate::{RelationPages, ResourceAccess, ResourceRoutes};
use kxed_livecell_sdui::{Effect, LivecellRuntime, ServerMessage, Viewer};

const RELOAD: &str = "$table.notes.$reload";

fn morphs(reply: &ServerMessage) -> String {
    reply
        .effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Morph { html, .. } => Some(html.as_str()),
            _ => None,
        })
        .collect()
}

fn heading(html: &str) -> &str {
    let open = "<h1 class=\"kxed-resource-page-heading\">";
    let start = html.find(open).expect("page heading") + open.len();
    let end = start + html[start..].find("</h1>").expect("heading end");
    &html[start..end]
}

#[tokio::test]
async fn a_denied_or_missing_list_offers_the_way_up_one_level() {
    let notes = Notes::seed();
    notes.set_access(ResourceAccess::none());
    let runtime = runtime_for(&notes);
    let mounted = runtime
        .mount("/notes", None, Viewer::anonymous())
        .await
        .unwrap();
    let html = mounted.html.__rendered();
    assert!(html.contains("data-status=\"403\""), "{html}");
    let extra = &html[html.find("kxed-result-extra").expect("result actions")..];
    assert!(
        extra.contains("href=\"/\"") && extra.contains("Up one level"),
        "{html}"
    );
    assert_eq!(heading(html), "Notes");
}

#[tokio::test]
async fn a_retryable_table_failure_reloads_the_same_query_in_place() {
    let notes = Notes::seed();
    notes.fail_loads(1);
    let runtime = runtime_for(&notes);
    let viewer = Viewer::anonymous();
    let mounted = runtime.mount("/notes", None, viewer.clone()).await.unwrap();
    let failed = mounted.html.__rendered();
    assert!(failed.contains("data-state=\"error\""), "{failed}");
    assert!(
        failed.contains(&format!("data-livecell-click=\"{RELOAD}\"")),
        "{failed}"
    );
    assert!(!failed.contains("First note"), "{failed}");

    let reply = runtime
        .handle(
            message(
                &mounted,
                "retry",
                mounted.revision,
                vec![],
                vec![call(RELOAD, vec![])],
            ),
            &viewer,
        )
        .await
        .unwrap();
    let html = morphs(&reply);
    assert!(html.contains("First note"), "{html}");
    assert!(!html.contains("data-state=\"error\""), "{html}");
    assert!(!html.contains(RELOAD), "{html}");
}

#[tokio::test]
async fn record_failures_keep_the_resource_in_the_header_and_the_status_in_the_result() {
    let notes = Notes::seed();
    for (path, header) in [
        ("/notes/99", "Note details"),
        ("/notes/99/edit", "Edit Note"),
    ] {
        let html = runtime_for(&notes)
            .mount(path, None, Viewer::anonymous())
            .await
            .unwrap()
            .html
            .__rendered()
            .to_string();
        assert_eq!(heading(&html), header, "{path}");
        assert_eq!(
            html.matches("Record not found").count(),
            1,
            "{path}: {html}"
        );
        assert!(html.contains("Back to Notes"), "{path}: {html}");
    }
}

#[tokio::test]
async fn a_malformed_owner_offers_the_owner_list() {
    let runtime = LivecellRuntime::default();
    RelationPages::new(
        ResourceRoutes::new("/projects/{project}/notes"),
        "project",
        |_: u64| Notes::seed(),
    )
    .register(&runtime)
    .unwrap();
    let html = runtime
        .mount("/projects/no-number/notes", None, Viewer::anonymous())
        .await
        .unwrap()
        .html
        .__rendered()
        .to_string();
    let extra = &html[html.find("kxed-result-extra").expect("result actions")..];
    assert!(
        extra.contains("href=\"/projects\"") && extra.contains("Up one level"),
        "{html}"
    );
}

#[tokio::test]
async fn a_denied_related_list_goes_up_to_the_owner_record() {
    let notes = Notes::seed();
    notes.set_access(ResourceAccess::none());
    let runtime = LivecellRuntime::default();
    RelationPages::new(
        ResourceRoutes::new("/projects/{project}/notes"),
        "project",
        move |_: u64| notes.clone(),
    )
    .register(&runtime)
    .unwrap();
    let html = runtime
        .mount("/projects/10/notes", None, Viewer::anonymous())
        .await
        .unwrap()
        .html
        .__rendered()
        .to_string();
    let extra = &html[html.find("kxed-result-extra").expect("result actions")..];
    assert!(extra.contains("href=\"/projects/10\""), "{html}");
}
