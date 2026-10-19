//! 返回上下文：列表把此刻的地址记成子页的 `return_to`，删除、取消、出错与新建结果未知后都回到带原查询的列表；
//! 不是本列表的 `return_to` 一律不认，回到裸列表地址。

use super::pages::runtime_for;
use super::support::Notes;
use super::{call, message, update};
use crate::resource::{ResourceError, ResourceRoutes, ACTION_DELETE, ACTION_SAVE};
use kxed_livecell_sdui::{Effect, ServerMessage, Viewer};
use serde_json::json;

const LIST_QUERY: &str = "notes_sort=title&notes_dir=desc";
const RETURN_TO: &str = "return_to=%2Fnotes%3Fnotes_sort%3Dtitle%26notes_dir%3Ddesc";

fn list() -> String {
    format!("/notes?{LIST_QUERY}")
}

fn navigated(reply: &ServerMessage) -> Vec<&str> {
    reply
        .effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Navigate { url } => Some(url.as_str()),
            _ => None,
        })
        .collect()
}

/// `href` 属性里的 `&` 按 HTML 转义写出。
fn href(url: &str) -> String {
    format!("href=\"{}\"", url.replace('&', "&amp;"))
}

#[tokio::test]
async fn list_links_carry_the_current_query_into_edit_and_create() {
    let notes = Notes::seed();
    let html = runtime_for(&notes)
        .mount("/notes", Some(LIST_QUERY), Viewer::anonymous())
        .await
        .expect("mount list")
        .html
        .__rendered()
        .to_string();
    let edit = html
        .find("/notes/1/edit?return_to=")
        .map(|start| &html[start..])
        .and_then(|rest| rest.split('"').next())
        .expect("edit link with return_to");
    let (_, query) = edit.split_once('?').expect("query");
    let routes = ResourceRoutes::new("/notes");
    let back = routes.return_to(Some(&query.replace("&amp;", "&")));
    assert!(back.starts_with("/notes?"), "{back}");
    assert!(
        back.contains("notes_sort=title") && back.contains("notes_dir=desc"),
        "{back}"
    );
    assert!(html.contains("/notes/create?return_to="), "{html}");

    let plain = runtime_for(&notes)
        .mount("/notes", None, Viewer::anonymous())
        .await
        .expect("mount plain list")
        .html
        .__rendered()
        .to_string();
    assert!(plain.contains("href=\"/notes/create\""), "{plain}");
    assert!(!plain.contains("return_to"), "{plain}");
}

#[tokio::test]
async fn edit_cancel_and_delete_return_to_the_filtered_list() {
    let notes = Notes::seed();
    let runtime = runtime_for(&notes);
    let viewer = Viewer::anonymous();
    let mounted = runtime
        .mount("/notes/1/edit", Some(RETURN_TO), viewer.clone())
        .await
        .expect("mount edit");
    assert!(mounted.html.__rendered().contains(&href(&list())));
    let deleted = runtime
        .handle(
            message(
                &mounted,
                "delete",
                mounted.revision,
                Vec::new(),
                vec![call(ACTION_DELETE, Vec::new())],
            ),
            &viewer,
        )
        .await
        .expect("delete event");
    assert_eq!(navigated(&deleted), [list().as_str()]);
}

#[tokio::test]
async fn view_and_failure_pages_keep_the_list_query() {
    let notes = Notes::seed();
    let runtime = runtime_for(&notes);
    let view = runtime
        .mount("/notes/1", Some(RETURN_TO), Viewer::anonymous())
        .await
        .expect("mount view")
        .html
        .__rendered()
        .to_string();
    assert!(
        view.contains(&format!("/notes/1/edit?from=view&amp;{RETURN_TO}")),
        "{view}"
    );
    let missing = runtime
        .mount("/notes/99", Some(RETURN_TO), Viewer::anonymous())
        .await
        .expect("mount missing record")
        .html
        .__rendered()
        .to_string();
    let extra = &missing[missing.find("kxed-result-extra").expect("result actions")..];
    assert!(extra.contains(&href(&list())), "{missing}");
}

#[tokio::test]
async fn an_edit_opened_from_the_detail_cancels_back_to_the_detail_and_deletes_to_the_list() {
    let notes = Notes::seed();
    let runtime = runtime_for(&notes);
    let viewer = Viewer::anonymous();
    let query = format!("from=view&{RETURN_TO}");
    let mounted = runtime
        .mount("/notes/1/edit", Some(&query), viewer.clone())
        .await
        .expect("mount edit from the detail");
    let html = mounted.html.__rendered();
    assert!(
        html.contains(&href(&format!("/notes/1?{RETURN_TO}"))),
        "{html}"
    );
    let deleted = runtime
        .handle(
            message(
                &mounted,
                "delete",
                mounted.revision,
                Vec::new(),
                vec![call(ACTION_DELETE, Vec::new())],
            ),
            &viewer,
        )
        .await
        .expect("delete event");
    assert_eq!(navigated(&deleted), [list().as_str()]);

    let direct = runtime
        .mount("/notes/1/edit", Some(RETURN_TO), viewer.clone())
        .await
        .expect("mount edit from the list");
    assert!(
        !direct.html.__rendered().contains("href=\"/notes/1?"),
        "a list entry cancels to the list"
    );
}

#[tokio::test]
async fn an_unconfirmed_create_returns_to_the_filtered_list() {
    let notes = Notes::seed();
    notes.fail_next_create(ResourceError::unconfirmed("Check the list"));
    let runtime = runtime_for(&notes);
    let viewer = Viewer::anonymous();
    let mounted = runtime
        .mount("/notes/create", Some(RETURN_TO), viewer.clone())
        .await
        .expect("mount create");
    let saved = runtime
        .handle(
            message(
                &mounted,
                "save",
                mounted.revision,
                vec![update("field:title", json!("Third note"))],
                vec![call(ACTION_SAVE, Vec::new())],
            ),
            &viewer,
        )
        .await
        .expect("save event");
    assert_eq!(navigated(&saved), [list().as_str()]);
}

#[test]
fn a_return_to_outside_the_list_falls_back_to_the_bare_list() {
    let routes = ResourceRoutes::new("/notes");
    for foreign in [
        "return_to=https%3A%2F%2Fevil.example%2F",
        "return_to=%2F%2Fevil.example",
        "return_to=%2Fnotes-archive%3Fx%3D1",
        "return_to=%2Fadmin",
        "return_to=%2Fnotes%23top",
        "return_to=%2Fnotes%3Fa%3D%0Ab",
    ] {
        assert_eq!(routes.return_to(Some(foreign)), "/notes", "{foreign}");
    }
    assert_eq!(routes.return_to(Some(RETURN_TO)), list());
    assert_eq!(
        routes.append_return_to(routes.edit("1"), "/elsewhere?x=1"),
        "/notes/1/edit"
    );
    assert_eq!(
        routes.append_return_to(routes.edit("1"), "/notes"),
        "/notes/1/edit"
    );
}
