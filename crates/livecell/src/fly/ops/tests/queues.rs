use super::{FakeAdmin, Store, operator, viewer};
use crate::fly::ops::{QueueStatus, QueuesResource};
use crate::fly::{ResourceContract, ResourceErrorKind};
use crate::sdui::{Language, cell_text};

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
    let page = QueuesResource::new(admin.shared());
    (admin, page)
}

#[test]
fn no_queues_render_their_own_empty_state() {
    let zh = Language::parse("zh-CN").unwrap();
    assert_eq!(
        QueuesResource::empty_heading(&Language::default()).as_deref(),
        Some("No queues")
    );
    assert_eq!(
        QueuesResource::empty_heading(&zh).as_deref(),
        Some("没有队列")
    );
    let description = QueuesResource::empty_description(&zh).expect("a description");
    assert!(
        description.contains("应用声明或配置的任务队列"),
        "{description}"
    );
}

#[test]
fn the_page_declares_its_queue_procedures() {
    let slots = QueuesResource::procedures().expect("queues declare procedures");
    assert_eq!(slots.access, Some("ops.queues.access"));
    assert_eq!(slots.list, Some("ops.queues.list"));
    assert_eq!(slots.find, Some("ops.queues.find"));
    assert_eq!(slots.actions, Some("ops.queues.action"));
}

/// 暂停只给运行中的队列，恢复只给暂停的队列；别人的租户或角色看不到动作。
#[tokio::test]
async fn only_operators_see_the_action_a_queue_allows() {
    let (_admin, page) = seeded();
    let operator = operator();
    let default = "default".to_owned();
    let mail = "mail".to_owned();
    assert!(
        page.authorize_action(&operator, "pause", Some(&default))
            .await
            .unwrap()
    );
    assert!(
        !page
            .authorize_action(&operator, "resume", Some(&default))
            .await
            .unwrap()
    );
    assert!(
        page.authorize_action(&operator, "resume", Some(&mail))
            .await
            .unwrap()
    );
    assert!(
        !page
            .authorize_action(&operator, "pause", Some(&mail))
            .await
            .unwrap()
    );
    for outsider in [viewer("2", "ops"), viewer("1", "acme")] {
        assert!(
            !page
                .authorize_action(&outsider, "pause", Some(&default))
                .await
                .unwrap()
        );
    }
    let unknown = viewer("3", "ops");
    let unknown = page.authorize_action(&unknown, "pause", Some(&default));
    assert_eq!(unknown.await.unwrap_err().kind(), ResourceErrorKind::Failed);
}

#[tokio::test]
async fn a_storage_failure_reaches_the_action_check() {
    let (admin, page) = seeded();
    admin.0.lock().unwrap().failing = true;
    let failed = page
        .authorize_action(&operator(), "pause", Some(&"default".to_owned()))
        .await;
    assert_eq!(failed.unwrap_err().kind(), ResourceErrorKind::Failed);
}

/// 写入后显示读数失效：同一秒内紧随的重挂不能沿用写入前的队列状态。
#[tokio::test]
async fn a_write_drops_the_displayed_queue_state() {
    let (admin, page) = seeded();
    let default = "default".to_owned();
    assert!(
        page.authorize_action(&operator(), "pause", Some(&default))
            .await
            .unwrap()
    );
    admin
        .0
        .lock()
        .unwrap()
        .queues
        .iter_mut()
        .find(|queue| queue.name == default)
        .expect("the seeded queue")
        .paused = true;
    assert!(
        page.authorize_action(&operator(), "pause", Some(&default))
            .await
            .unwrap()
    );
    page.invalidate();
    assert!(
        !page
            .authorize_action(&operator(), "pause", Some(&default))
            .await
            .unwrap()
    );
}

/// 每个动作的成功通知写出对象与结果，三种内置语言都有文案。
#[test]
fn every_queue_action_reports_its_own_result() {
    let zh = Language::parse("zh-CN").unwrap();
    let (_, page) = seeded();
    let notices: Vec<String> = page
        .actions()
        .iter()
        .map(|action| action.success_text(&zh))
        .collect();
    assert_eq!(notices, ["已暂停队列", "已恢复队列"]);
}

#[test]
fn the_queue_row_carries_the_backlog_split() {
    let queue = queue("default", false);
    let row = serde_json::json!({
        "name": queue.name,
        "unfinished": queue.unfinished(),
    });
    assert_eq!(cell_text(row.get("name")), "default");
    assert_eq!(row["unfinished"], 11);
}

#[test]
fn queues_table_defaults_to_name_asc_and_declares_sortable_columns() {
    use crate::sdui::{MemoryRecords, TableSort, TableState};

    let defaults = QueuesResource::table_defaults();
    assert!(defaults.uses_cursor());
    assert_eq!(defaults.sort(), Some(&TableSort::ascending("name")));

    let state = TableState::new("queues", MemoryRecords::new([]));
    let caps = QueuesResource::table(&state).capabilities();
    for col in [
        "name",
        "paused",
        "scheduled",
        "queued",
        "running",
        "waiting",
        "unfinished",
    ] {
        assert!(caps.allows_sort(col), "{col} must be sortable");
    }
}

#[tokio::test]
async fn queues_table_renders_action_toggle_refresh_and_popconfirm_header() {
    use crate::fly::{ListPage, ViewPage};
    use crate::sdui::{
        ComponentFuture, LiveResult, LivecellRuntime, ProcedureInfo, ProcedureKind,
        ProcedureRunner, Viewer,
    };
    use serde_json::{Value, json};
    use std::any::Any;
    use std::sync::Arc;

    struct QueueSlots;

    impl ProcedureRunner for QueueSlots {
        fn call<'a>(
            &'a self,
            _: &'a Viewer,
            name: &'a str,
            input: Value,
        ) -> ComponentFuture<'a, LiveResult<Value>> {
            Box::pin(async move {
                match name {
                    "ops.queues.access" => Ok(json!(["list", "view"])),
                    "ops.queues.list" => Ok(json!({
                        "data": [
                            {"id": "default", "name": "default", "paused": false, "unfinished": 0},
                            {"id": "mail", "name": "mail", "paused": true, "unfinished": 3}
                        ],
                        "meta": {"has_more": false, "next_cursor": null}
                    })),
                    "ops.queues.find" => Ok(json!({
                        "id": input["id"],
                        "name": input["id"],
                        "paused": false,
                        "unfinished": 0
                    })),
                    _ => Ok(Value::Null),
                }
            })
        }

        fn admit_many<'a>(
            &'a self,
            _: &'a Viewer,
            _: &'a str,
            keys: Vec<Value>,
        ) -> ComponentFuture<'a, LiveResult<Vec<bool>>> {
            Box::pin(async move { Ok(vec![true; keys.len().max(1)]) })
        }

        fn validate<'a>(
            &'a self,
            _: &'a Viewer,
            _: &'a str,
            _: Value,
        ) -> ComponentFuture<'a, LiveResult> {
            Box::pin(async { Ok(()) })
        }

        fn describe(&self, name: &str) -> Option<ProcedureInfo> {
            Some(ProcedureInfo::new(
                ProcedureKind::Mutation,
                false,
                name != "ops.queues.list",
            ))
        }

        fn as_any(&self) -> &dyn Any {
            self
        }
    }

    let (_admin, resource) = seeded();
    let runtime = LivecellRuntime::default();
    assert!(runtime.set_procedure_runner(Arc::new(QueueSlots)));
    let list_res = resource.clone();
    runtime
        .page("/queues", move || ListPage::make(list_res.clone()))
        .unwrap();
    let view_res = resource;
    runtime
        .page("/queues/{id}", move || ViewPage::make(view_res.clone()))
        .unwrap();

    let list = runtime.test("/queues", operator()).await.unwrap();
    let html = crate::fly::strip_kx_anchors(list.html());
    assert!(
        html.contains("data-livecell-click=\"$table.queues.$reload\""),
        "{html}"
    );
    assert!(html.contains("Refresh</button>"), "{html}");
    assert!(html.contains("kxed-action-toggle"), "{html}");
    assert!(html.contains("aria-checked=\"true\""), "{html}");
    assert!(html.contains("aria-checked=\"false\""), "{html}");
    assert!(html.contains(">Active</span>"), "{html}");
    assert!(html.contains(">Paused</span>"), "{html}");
    assert!(html.contains("Pause this queue?"), "{html}");
    assert!(
        html.contains("data-livecell-click=\"$resource.action.resume\""),
        "{html}"
    );
    assert!(!html.contains("kxed-table-row-actions"), "{html}");
    super::assert_csp_subset(&html);

    let detail = runtime.test("/queues/default", operator()).await.unwrap();
    let detail_html = crate::fly::strip_kx_anchors(detail.html());
    assert!(
        detail_html.contains("kxed-popconfirm-panel"),
        "{detail_html}"
    );
    assert!(detail_html.contains("Pause this queue?"), "{detail_html}");
    super::assert_csp_subset(&detail_html);
}
