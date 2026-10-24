//! 契约默认实现：校验与提交面从 `form()` 派生，service 标了字段的错误落到字段上。

use super::pages::{call, message, update};
use super::support::Drafts;
use crate::resource::{
    CreatePage, EditPage, ListPage, ResourceContract, ResourceError, ACTION_SAVE,
};
use kxed_livecell_sdui::{modal_field, Effect, LivecellRuntime, ServerMessage, Viewer};
use serde_json::json;

const PUBLISH: &str = "$resource.action.publish";

pub(super) fn runtime_for(drafts: &Drafts) -> LivecellRuntime {
    let routes = Drafts::routes();
    let runtime = LivecellRuntime::default();
    let list = drafts.clone();
    runtime
        .page(routes.index_pattern(), move || ListPage::make(list.clone()))
        .expect("list route");
    let create = drafts.clone();
    runtime
        .page(routes.create_pattern(), move || {
            CreatePage::make(create.clone())
        })
        .expect("create route");
    let edit = drafts.clone();
    runtime
        .page(routes.edit_pattern(), move || EditPage::make(edit.clone()))
        .expect("edit route");
    runtime
}

pub(super) fn field_errors(reply: &ServerMessage) -> Vec<String> {
    reply
        .effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Validation { errors } => errors
                .as_object()
                .map(|errors| errors.keys().cloned().collect::<Vec<_>>()),
            _ => None,
        })
        .flatten()
        .collect()
}

pub(super) fn morphed(reply: &ServerMessage, text: &str) -> bool {
    reply
        .effects
        .iter()
        .any(|effect| matches!(effect, Effect::Morph { html, .. } if html.contains(text)))
}

#[tokio::test]
async fn create_runs_the_form_rules_and_submits_only_form_fields() {
    let drafts = Drafts::seed();
    let runtime = runtime_for(&drafts);
    let viewer = Viewer::anonymous();
    let mounted = runtime
        .mount("/draft-notes/create", None, viewer.clone())
        .await
        .unwrap();
    let rejected = runtime
        .handle(
            message(
                &mounted,
                "empty",
                mounted.revision,
                vec![],
                vec![call(ACTION_SAVE, vec![])],
            ),
            &viewer,
        )
        .await
        .unwrap();
    assert_eq!(field_errors(&rejected), ["title"]);
    assert!(drafts.data().created.is_empty());

    let forged = vec![
        update("field:title", json!("Hello")),
        update("field:status", json!("published")),
        update("field:role", json!("admin")),
    ];
    let accepted = runtime
        .handle(
            message(
                &mounted,
                "save",
                rejected.revision,
                forged,
                vec![call(ACTION_SAVE, vec![])],
            ),
            &viewer,
        )
        .await
        .unwrap();
    assert_eq!(accepted.error, None);
    assert_eq!(drafts.data().created, [json!({"title": "Hello"})]);
}

#[tokio::test]
async fn an_invalid_service_error_lands_on_its_field_and_keeps_the_form() {
    let drafts = Drafts::seed();
    drafts.fail_next_write(ResourceError::invalid("Title is already used").on_field("title"));
    let runtime = runtime_for(&drafts);
    let viewer = Viewer::anonymous();
    let mounted = runtime
        .mount("/draft-notes/create", None, viewer.clone())
        .await
        .unwrap();
    let reply = runtime
        .handle(
            message(
                &mounted,
                "save",
                mounted.revision,
                vec![update("field:title", json!("Plan"))],
                vec![call(ACTION_SAVE, vec![])],
            ),
            &viewer,
        )
        .await
        .unwrap();
    assert_eq!(field_errors(&reply), ["title"]);
    // 字段错误只落在字段下方：不再发通知，提交区上方也没有服务错误提示。
    assert!(!morphed(&reply, "data-notification-id="));
    assert!(!morphed(&reply, "class=\"kxed-alert"));
    assert!(!reply
        .effects
        .iter()
        .any(|effect| matches!(effect, Effect::Navigate { .. })));
    assert!(drafts.data().created.is_empty());
}

/// 字段落点不看错误种类：Conflict 与 NotFound 标了字段同样落在字段下方，提交区上方没有提示。
#[tokio::test]
async fn a_field_error_of_any_kind_lands_on_its_field() {
    for (path, error) in [
        (
            "/draft-notes/create",
            ResourceError::conflict("Title is taken"),
        ),
        (
            "/draft-notes/1/edit",
            ResourceError::not_found("No such title"),
        ),
    ] {
        let drafts = Drafts::seed();
        drafts.fail_next_write(error.on_field("title"));
        let runtime = runtime_for(&drafts);
        let viewer = Viewer::anonymous();
        let mounted = runtime.mount(path, None, viewer.clone()).await.unwrap();
        let input = vec![update("field:title", json!("Plan"))];
        let save = vec![call(ACTION_SAVE, vec![])];
        let reply = runtime
            .handle(
                message(&mounted, "save", mounted.revision, input, save),
                &viewer,
            )
            .await
            .unwrap();
        assert_eq!(field_errors(&reply), ["title"], "{path}");
        assert!(!morphed(&reply, "class=\"kxed-alert"), "{path}");
    }

    let drafts = Drafts::seed();
    let runtime = runtime_for(&drafts);
    let viewer = Viewer::anonymous();
    let mounted = runtime
        .mount("/draft-notes", None, viewer.clone())
        .await
        .unwrap();
    drafts.fail_next_write(ResourceError::conflict("Title is taken").on_field("title"));
    let title = modal_field(PUBLISH, "title");
    let input = vec![update(&format!("field:{title}"), json!("Soon"))];
    let reply = runtime
        .handle(
            message(
                &mounted,
                "publish",
                mounted.revision,
                input,
                vec![call(PUBLISH, vec![])],
            ),
            &viewer,
        )
        .await
        .unwrap();
    assert_eq!(field_errors(&reply), [title]);
    assert!(drafts.data().actions.is_empty());
}

#[tokio::test]
async fn edit_keeps_non_form_keys_of_the_record_after_saving() {
    let drafts = Drafts::seed();
    let runtime = runtime_for(&drafts);
    let viewer = Viewer::anonymous();
    let mounted = runtime
        .mount("/draft-notes/1/edit", None, viewer.clone())
        .await
        .unwrap();
    assert!(mounted.html.__rendered().contains("Edit Plan by owner-7"));
    let reply = runtime
        .handle(
            message(
                &mounted,
                "save",
                mounted.revision,
                vec![update("field:title", json!("Renamed"))],
                vec![call(ACTION_SAVE, vec![])],
            ),
            &viewer,
        )
        .await
        .unwrap();
    assert_eq!(reply.error, None);
    assert_eq!(drafts.data().updated, [json!({"title": "Renamed"})]);
    assert!(morphed(&reply, "Edit Renamed by owner-7"));
}

#[tokio::test]
async fn an_action_without_a_validator_checks_its_modal_form() {
    let drafts = Drafts::seed();
    let runtime = runtime_for(&drafts);
    let viewer = Viewer::anonymous();
    let mounted = runtime
        .mount("/draft-notes", None, viewer.clone())
        .await
        .unwrap();
    let title = modal_field(PUBLISH, "title");
    let rejected = runtime
        .handle(
            message(
                &mounted,
                "empty",
                mounted.revision,
                vec![],
                vec![call(PUBLISH, vec![])],
            ),
            &viewer,
        )
        .await
        .unwrap();
    assert_eq!(field_errors(&rejected), std::slice::from_ref(&title));
    assert!(drafts.data().actions.is_empty());

    drafts.fail_next_write(ResourceError::invalid("Title is too vague").on_field("title"));
    let input = vec![update(&format!("field:{title}"), json!("Soon"))];
    let refused = runtime
        .handle(
            message(
                &mounted,
                "refused",
                rejected.revision,
                input,
                vec![call(PUBLISH, vec![])],
            ),
            &viewer,
        )
        .await
        .unwrap();
    assert_eq!(field_errors(&refused), [title]);
    assert!(drafts.data().actions.is_empty());

    let accepted = runtime
        .handle(
            message(
                &mounted,
                "publish",
                refused.revision,
                vec![],
                vec![call(PUBLISH, vec![])],
            ),
            &viewer,
        )
        .await
        .unwrap();
    assert_eq!(accepted.error, None);
    assert_eq!(drafts.data().actions, [json!({"title": "Soon"})]);
}

#[tokio::test]
async fn the_default_list_table_has_a_column_per_form_field() {
    let drafts = Drafts::seed();
    let mounted = runtime_for(&drafts)
        .mount("/draft-notes", None, Viewer::anonymous())
        .await
        .unwrap();
    let html = mounted.html.__rendered();
    assert!(
        html.contains(">Title<") && html.contains(">Status<"),
        "{html}"
    );
    assert!(
        html.contains(">draft<") && !html.contains("owner-7"),
        "{html}"
    );
}

/// 没有行链接与 Record 动作的资源，本页没有一行能删时不生成固定操作列，能删时才有。
#[tokio::test]
async fn a_list_without_any_row_operation_has_no_actions_column() {
    for (read_only, expected) in [(true, false), (false, true)] {
        let drafts = Drafts::seed();
        drafts.data().read_only = read_only;
        let mounted = runtime_for(&drafts)
            .mount("/draft-notes", None, Viewer::anonymous())
            .await
            .unwrap();
        let html = mounted.html.__rendered();
        assert!(html.contains(">Plan<"), "{html}");
        assert_eq!(html.contains("kxed-table-fixed-end"), expected, "{html}");
    }
}

#[test]
fn the_default_infolist_lists_the_form_fields() {
    let record = json!({"title": "Plan", "status": "draft", "owner": "owner-7"});
    let html = Drafts::infolist(&record).render().into_string();
    assert!(html.contains("Plan") && html.contains("Status"), "{html}");
    assert!(!html.contains("owner-7"), "{html}");
}
