//! 删掉末页的最后一条记录后，列表回到仍有数据的最后一页并把地址改写成那一页，不停在越界的空页上。

use super::pages::runtime_for;
use super::support::Notes;
use super::{call, message};
use crate::resource::ACTION_DELETE;
use kxed_livecell_sdui::{Effect, ServerMessage, Viewer};
use serde_json::json;

const SECOND_PAGE: &str = "notes_per_page=2&notes_page=2";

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

fn list_html(reply: &ServerMessage) -> &str {
    reply
        .effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Morph { html, .. } if html.contains("Note 1") => Some(html.as_str()),
            _ => None,
        })
        .expect("list morph")
}

#[tokio::test]
async fn deleting_the_only_row_of_the_last_page_shows_the_page_before() {
    let notes = Notes::with_rows(3);
    let runtime = runtime_for(&notes);
    let viewer = Viewer::anonymous();
    let mounted = runtime
        .mount("/notes", Some(SECOND_PAGE), viewer.clone())
        .await
        .expect("mount the second page");
    let html = mounted.html.__rendered();
    assert!(
        html.contains("Note 3") && !html.contains("Note 1"),
        "{html}"
    );

    let reply = runtime
        .handle(
            message(
                &mounted,
                "delete-3",
                mounted.revision,
                Vec::new(),
                vec![call(ACTION_DELETE, vec![json!("3")])],
            ),
            &viewer,
        )
        .await
        .expect("delete the last row");
    assert_eq!(reply.error, None);
    let html = list_html(&reply);
    assert!(
        html.contains("Note 2") && !html.contains("Note 3"),
        "{html}"
    );
    assert_eq!(navigated(&reply), ["/notes?notes_per_page=2"]);
}

#[tokio::test]
async fn a_bookmarked_page_past_the_end_opens_the_last_page() {
    let notes = Notes::with_rows(3);
    let html = runtime_for(&notes)
        .mount(
            "/notes",
            Some("notes_per_page=2&notes_page=9"),
            Viewer::anonymous(),
        )
        .await
        .expect("mount a page past the end")
        .html
        .__rendered()
        .to_string();
    assert!(
        html.contains("Note 3") && !html.contains("Note 1"),
        "{html}"
    );
}
