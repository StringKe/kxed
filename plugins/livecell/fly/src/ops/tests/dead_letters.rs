use super::logs::Writes;
use super::{letter, mount, operator, operators, role_of, viewer, FakeAdmin, Store};
use crate::ops::DeadLettersResource;
use crate::{ActionTarget, ListPage, ResourceContract, ResourceErrorKind, ResourceOperation};
use kxed_livecell_sdui::{cell_text, Language, LivecellRuntime, Locale, RecordPage, TableQuery};
use serde_json::Value;

fn seeded(count: usize) -> (FakeAdmin, DeadLettersResource) {
    let letters = (1..=count)
        .map(|at| letter(&format!("t{at}"), "charge"))
        .collect();
    let admin = FakeAdmin::with(Store {
        letters,
        ..Store::default()
    });
    let page = DeadLettersResource::new(admin.shared(), operators(), role_of).unwrap();
    (admin, page)
}

fn ids(page: &RecordPage) -> Vec<String> {
    page.records()
        .iter()
        .map(|row| cell_text(row.value().get("id")))
        .collect()
}

fn next(page: &RecordPage) -> Option<String> {
    page.cursors()
        .and_then(|cursors| cursors.next())
        .map(str::to_owned)
}

fn first_page(per_page: u32) -> TableQuery {
    DeadLettersResource::table_defaults().with_per_page(per_page)
}

fn bulk(ids: &[&str]) -> ActionTarget<String> {
    ActionTarget::Bulk(ids.iter().map(|id| (*id).to_owned()).collect())
}

#[tokio::test]
async fn an_empty_dead_letter_list_renders_the_first_use_empty_state() {
    let (_, page) = seeded(0);
    let html = mount(&page, operator()).await;
    let empty = &html[html.find("class=\"kxed-empty\"").expect("empty state")..];
    assert!(empty.contains("No dead letters"), "{html}");
    assert!(!html.contains("Nothing here yet"), "{html}");
    assert!(!html.contains("data-status=\"403\""), "{html}");
    assert!(!html.contains("data-state=\"error\""), "{html}");

    let runtime = LivecellRuntime::default();
    let catalog = crate::i18n::catalog_builder().unwrap().build();
    let supported = catalog.locales();
    runtime.i18n(catalog, Locale::en(), supported).unwrap();
    let path = DeadLettersResource::routes().index_pattern().to_owned();
    runtime
        .page(path.clone(), move || ListPage::make(page.clone()))
        .unwrap();
    let zh = Locale::parse("zh-CN").unwrap();
    let mounted = runtime
        .mount_localized(&path, None, operator(), None, zh)
        .await
        .unwrap();
    let html = mounted.html.__rendered().to_string();
    assert!(html.contains("没有死信"), "{html}");
    assert!(html.contains("用完重试次数的任务会显示在这里"), "{html}");
}

#[tokio::test]
async fn dead_letters_are_listed_page_by_page_with_their_last_failure() {
    let (_, page) = seeded(3);
    let operator = operator();
    let access = page.access(&operator, None).await.unwrap();
    assert!(access.allows(ResourceOperation::List));
    assert!(!access.allows(ResourceOperation::Delete));
    let first = page.list(&operator, &first_page(2)).await.unwrap();
    assert_eq!(ids(&first), ["t1", "t2"]);
    let row = first.records()[0].value();
    assert_eq!(row["failure_code"], "payment_declined");
    assert!(cell_text(row.get("failed_at")).ends_with('Z'));
    let mut query = first_page(2);
    query.set_cursor(next(&first));
    let rest = page.list(&operator, &query).await.unwrap();
    assert_eq!(ids(&rest), ["t3"]);
    assert_eq!(next(&rest), None);

    let html = mount(&page, operator).await;
    assert!(
        html.contains("card declined") && html.contains("charge"),
        "{html}"
    );
}

#[tokio::test]
async fn bulk_replay_resubmits_the_selection_and_skips_letters_already_handled() {
    let (admin, page) = seeded(4);
    let operator = operator();
    assert!(page
        .authorize_action(&operator, "replay_selected", None)
        .await
        .unwrap());
    page.run_action(
        &operator,
        "replay",
        &ActionTarget::Record("t2".to_owned()),
        &Value::Null,
    )
    .await
    .unwrap();
    page.run_action(
        &operator,
        "replay_selected",
        &bulk(&["t1", "t2", "t3"]),
        &Value::Null,
    )
    .await
    .unwrap();
    let store = admin.0.lock().unwrap();
    assert_eq!(store.replayed, ["t2", "t1", "t3"]);
    let left: Vec<&str> = store.letters.iter().map(|row| row.id.as_str()).collect();
    assert_eq!(left, ["t4"]);
}

/// 中途失败的批量重放照样记下已重放的部分，再执行一次只记这次新重放的。
#[tokio::test]
async fn a_storage_failure_stops_bulk_replay_and_a_retry_finishes_the_rest() {
    let (writes, _guard) = Writes::capture();
    let (admin, page) = seeded(3);
    let operator = operator();
    admin.0.lock().unwrap().fail_replay_at = Some("t2".to_owned());
    let selection = bulk(&["t1", "t2", "t3"]);
    let failed = page
        .run_action(&operator, "replay_selected", &selection, &Value::Null)
        .await;
    assert_eq!(failed.unwrap_err().kind(), ResourceErrorKind::Failed);
    assert_eq!(admin.0.lock().unwrap().replayed, ["t1"]);
    let replay = |targets: &str| ("dead_letter.replay".to_owned(), targets.to_owned());
    assert_eq!(writes.taken(), [replay("t1")]);
    admin.0.lock().unwrap().fail_replay_at = None;
    page.run_action(&operator, "replay_selected", &selection, &Value::Null)
        .await
        .unwrap();
    assert_eq!(admin.0.lock().unwrap().replayed, ["t1", "t2", "t3"]);
    assert_eq!(writes.taken(), [replay("t1"), replay("t2,t3")]);

    admin.0.lock().unwrap().failing = true;
    let listed = page.list(&operator, &first_page(10)).await;
    assert_eq!(listed.unwrap_err().kind(), ResourceErrorKind::Failed);
    let html = mount(&page, operator).await;
    assert!(html.contains("data-state=\"error\""), "{html}");
}

#[tokio::test]
async fn purging_removes_letters_and_a_letter_already_gone_is_not_found() {
    let (admin, page) = seeded(3);
    let operator = operator();
    let t1 = ActionTarget::Record("t1".to_owned());
    page.run_action(&operator, "purge", &t1, &Value::Null)
        .await
        .unwrap();
    let again = page.run_action(&operator, "purge", &t1, &Value::Null).await;
    assert_eq!(again.unwrap_err().kind(), ResourceErrorKind::NotFound);
    page.run_action(
        &operator,
        "purge_selected",
        &bulk(&["t1", "t2", "t3"]),
        &Value::Null,
    )
    .await
    .unwrap();
    assert!(admin.0.lock().unwrap().letters.is_empty());
    assert!(admin.0.lock().unwrap().replayed.is_empty());
}

#[tokio::test]
async fn people_other_than_operators_cannot_list_replay_or_purge() {
    let (admin, page) = seeded(2);
    for outsider in [viewer("2", "ops"), viewer("1", "acme")] {
        assert!(!page
            .access(&outsider, None)
            .await
            .unwrap()
            .allows(ResourceOperation::List));
        let listed = page.list(&outsider, &first_page(10)).await;
        assert_eq!(listed.unwrap_err().kind(), ResourceErrorKind::Denied);
        for action in ["replay", "purge", "replay_selected", "purge_selected"] {
            assert!(!page
                .authorize_action(&outsider, action, None)
                .await
                .unwrap());
        }
        let replayed = page
            .run_action(&outsider, "replay_selected", &bulk(&["t1"]), &Value::Null)
            .await;
        assert_eq!(replayed.unwrap_err().kind(), ResourceErrorKind::Denied);
        let html = mount(&page, outsider).await;
        assert!(html.contains("data-status=\"403\""), "{html}");
    }
    assert_eq!(admin.0.lock().unwrap().letters.len(), 2);
    let row = ActionTarget::Record("t1".to_owned());
    let mismatched = page
        .run_action(&operator(), "replay_selected", &row, &Value::Null)
        .await;
    assert_eq!(mismatched.unwrap_err().kind(), ResourceErrorKind::Denied);
}

/// 每个动作的成功通知写出对象与结果，两种内置语言都有文案。
#[test]
fn every_dead_letter_action_reports_its_own_result() {
    let zh = Language::parse("zh-CN").unwrap();
    let notices: Vec<String> = DeadLettersResource::actions()
        .iter()
        .map(|action| action.success_text(&zh))
        .collect();
    assert_eq!(
        notices,
        [
            "已重放死信",
            "已清除死信",
            "已重放所选死信",
            "已清除所选死信"
        ]
    );
}
