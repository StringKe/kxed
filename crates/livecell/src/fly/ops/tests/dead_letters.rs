use super::{operator, viewer};
use crate::fly::ops::DeadLettersResource;
use crate::fly::{ResourceContract, ResourceErrorKind};
use crate::sdui::Language;

fn page() -> DeadLettersResource {
    DeadLettersResource::new()
}

#[test]
fn no_dead_letters_render_their_own_empty_state() {
    let zh = Language::parse("zh-CN").unwrap();
    assert_eq!(
        DeadLettersResource::empty_heading(&Language::default()).as_deref(),
        Some("No dead letters")
    );
    assert_eq!(
        DeadLettersResource::empty_heading(&zh).as_deref(),
        Some("没有死信")
    );
    let description = DeadLettersResource::empty_description(&zh).expect("a description");
    assert!(
        description.contains("用完重试次数的任务会显示在这里"),
        "{description}"
    );
}

#[test]
fn the_page_declares_its_dead_letter_procedures() {
    let slots = DeadLettersResource::procedures().expect("dead letters declare procedures");
    assert_eq!(slots.access, Some("ops.dead_letters.access"));
    assert_eq!(slots.list, Some("ops.dead_letters.list"));
    assert_eq!(slots.find, Some("ops.dead_letters.find"));
    assert_eq!(slots.actions, Some("ops.dead_letters.action"));
    assert_eq!(slots.create, None);
}

#[tokio::test]
async fn only_operators_see_the_dead_letter_actions() {
    let page = page();
    let operator = operator();
    for action in ["replay", "purge", "replay_selected", "purge_selected"] {
        assert!(
            page.authorize_action(&operator, action, None)
                .await
                .unwrap(),
            "{action}"
        );
    }
    assert!(!page
        .authorize_action(&operator, "unknown", None)
        .await
        .unwrap());
    for outsider in [viewer("2", "ops"), viewer("1", "acme")] {
        assert!(!page
            .authorize_action(&outsider, "replay", None)
            .await
            .unwrap());
    }
    let unknown = viewer("3", "ops");
    let failed = page.authorize_action(&unknown, "replay", None).await;
    assert_eq!(failed.unwrap_err().kind(), ResourceErrorKind::Failed);
}

#[test]
fn every_dead_letter_action_reports_its_own_result() {
    let zh = Language::parse("zh-CN").unwrap();
    let notices: Vec<String> = DeadLettersResource::actions()
        .iter()
        .map(|action| action.success_text(&zh))
        .collect();
    assert_eq!(notices.len(), 4);
    assert!(notices.iter().all(|notice| !notice.is_empty()));
}

#[test]
fn dead_letters_table_defaults_to_failed_at_desc_and_declares_sortable_columns() {
    use crate::sdui::{MemoryRecords, TableSort, TableState};

    let defaults = DeadLettersResource::table_defaults();
    assert!(defaults.uses_cursor());
    assert_eq!(defaults.sort(), Some(&TableSort::descending("failed_at")));

    let state = TableState::new("dead_letters", MemoryRecords::new([]));
    let caps = DeadLettersResource::table(&state).capabilities();
    assert!(caps.allows_sort("failed_at"));
    assert!(caps.allows_sort("name"));
}
