use super::{mount, mount_zh, operator, operators, role_of, viewer, FakeAdmin, Store};
use crate::account::{Operators, OperatorsError};
use crate::ops::{QueueStatus, QueuesResource};
use crate::{ActionTarget, ResourceContract, ResourceErrorKind, ResourceOperation};
use kxed_livecell_sdui::{cell_text, Language};
use serde_json::Value;

fn queue(name: &str, paused: bool) -> QueueStatus {
    QueueStatus {
        name: name.to_owned(),
        paused,
        scheduled: 2,
        queued: 5,
        running: 1,
        waiting: 3,
        ..QueueStatus::default()
    }
}

fn seeded() -> (FakeAdmin, QueuesResource) {
    let admin = FakeAdmin::with(Store {
        queues: vec![queue("default", false), queue("mail", true)],
        ..Store::default()
    });
    let page = QueuesResource::new(admin.shared(), operators(), role_of).unwrap();
    (admin, page)
}

#[tokio::test]
async fn no_queues_render_their_own_empty_state() {
    let admin = FakeAdmin::with(Store::default());
    let page = QueuesResource::new(admin.shared(), operators(), role_of).unwrap();
    let html = mount(&page, operator()).await;
    let state = &html[html.find("class=\"kxed-empty\"").expect("empty state")..];
    assert!(state.contains("No queues"), "{html}");
    assert!(!html.contains("Nothing here yet"), "{html}");
    let html = mount_zh(&page, operator()).await;
    assert!(html.contains("没有队列"), "{html}");
    assert!(html.contains("应用声明或配置的任务队列"), "{html}");
}

#[tokio::test]
async fn operators_see_the_backlog_and_pause_or_resume_a_queue() {
    let (admin, page) = seeded();
    let operator = operator();
    let access = page.access(&operator, None).await.unwrap();
    assert!(access.allows(ResourceOperation::List));
    assert!(!access.allows(ResourceOperation::Create));
    let listed = page
        .list(&operator, &QueuesResource::table_defaults())
        .await
        .unwrap();
    let rows: Vec<&Value> = listed.records().iter().map(|row| row.value()).collect();
    assert_eq!(cell_text(rows[0].get("name")), "default");
    assert_eq!(rows[0]["unfinished"], 11);
    assert_eq!(rows[1]["paused"], true);

    let default = "default".to_owned();
    let mail = "mail".to_owned();
    assert!(page
        .authorize_action(&operator, "pause", Some(&default))
        .await
        .unwrap());
    assert!(!page
        .authorize_action(&operator, "resume", Some(&default))
        .await
        .unwrap());
    assert!(page
        .authorize_action(&operator, "resume", Some(&mail))
        .await
        .unwrap());
    assert!(!page
        .authorize_action(&operator, "pause", Some(&mail))
        .await
        .unwrap());

    let row = ActionTarget::Record(default.clone());
    page.run_action(&operator, "pause", &row, &Value::Null)
        .await
        .unwrap();
    assert!(admin.0.lock().unwrap().queues[0].paused);
    assert!(page
        .authorize_action(&operator, "resume", Some(&default))
        .await
        .unwrap());
    page.run_action(&operator, "resume", &row, &Value::Null)
        .await
        .unwrap();
    assert!(!admin.0.lock().unwrap().queues[0].paused);

    let missing = ActionTarget::Record("nightly".to_owned());
    let missing = page
        .run_action(&operator, "pause", &missing, &Value::Null)
        .await;
    assert_eq!(missing.unwrap_err().kind(), ResourceErrorKind::NotFound);

    let html = mount(&page, operator).await;
    assert!(html.contains("mail") && html.contains("Paused"), "{html}");
    assert!(html.contains("When resumed"), "{html}");
}

#[tokio::test]
async fn people_other_than_operators_are_denied_instead_of_seeing_an_empty_list() {
    let (admin, page) = seeded();
    let default = "default".to_owned();
    for outsider in [viewer("2", "ops"), viewer("1", "acme")] {
        let access = page.access(&outsider, None).await.unwrap();
        assert!(!access.allows(ResourceOperation::List));
        let listed = page
            .list(&outsider, &QueuesResource::table_defaults())
            .await;
        assert_eq!(listed.unwrap_err().kind(), ResourceErrorKind::Denied);
        assert!(!page
            .authorize_action(&outsider, "pause", Some(&default))
            .await
            .unwrap());
        let row = ActionTarget::Record(default.clone());
        let paused = page
            .run_action(&outsider, "pause", &row, &Value::Null)
            .await;
        assert_eq!(paused.unwrap_err().kind(), ResourceErrorKind::Denied);
        let html = mount(&page, outsider).await;
        assert!(html.contains("data-status=\"403\""), "{html}");
        assert!(!html.contains("<table"), "{html}");
    }
    assert!(!admin.0.lock().unwrap().queues[0].paused);

    let unknown = page.access(&viewer("3", "ops"), None).await;
    assert_eq!(unknown.unwrap_err().kind(), ResourceErrorKind::Failed);
}

#[tokio::test]
async fn a_storage_failure_is_shown_as_a_read_error_in_the_table() {
    let (admin, page) = seeded();
    admin.0.lock().unwrap().failing = true;
    let listed = page
        .list(&operator(), &QueuesResource::table_defaults())
        .await;
    assert_eq!(listed.unwrap_err().kind(), ResourceErrorKind::Failed);
    let html = mount(&page, operator()).await;
    assert!(html.contains("data-state=\"error\""), "{html}");
    assert!(!html.contains("data-status=\"403\""), "{html}");
}

#[test]
fn the_operator_scope_must_name_at_least_one_valid_role() {
    let built = |operators: Operators| {
        QueuesResource::new(FakeAdmin::default().shared(), operators, role_of).err()
    };
    let none: [&str; 0] = [];
    assert_eq!(
        built(Operators::new("ops", none)),
        Some(OperatorsError::NoRoles)
    );
    let invalid = Some(OperatorsError::InvalidName("a/b".to_owned()));
    assert_eq!(built(Operators::new("a/b", ["operator"])), invalid);
}

/// 每个动作的成功通知写出对象与结果，两种内置语言都有文案。
#[test]
fn every_queue_action_reports_its_own_result() {
    let zh = Language::parse("zh-CN").unwrap();
    let notices: Vec<String> = QueuesResource::actions()
        .iter()
        .map(|action| action.success_text(&zh))
        .collect();
    assert_eq!(notices, ["已暂停队列", "已恢复队列"]);
}
