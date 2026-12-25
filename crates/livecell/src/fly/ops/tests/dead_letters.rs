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
    assert!(
        !page
            .authorize_action(&operator, "unknown", None)
            .await
            .unwrap()
    );
    for outsider in [viewer("2", "ops"), viewer("1", "acme")] {
        assert!(
            !page
                .authorize_action(&outsider, "replay", None)
                .await
                .unwrap()
        );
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

#[tokio::test]
async fn dead_letters_table_renders_refresh_record_popconfirm_and_bulk_modal() {
    use crate::fly::ListPage;
    use crate::sdui::{
        ComponentFuture, LiveResult, LivecellRuntime, ProcedureInfo, ProcedureKind,
        ProcedureRunner, Viewer,
    };
    use serde_json::{Value, json};
    use std::any::Any;
    use std::sync::Arc;

    struct DeadLetterSlots;

    impl ProcedureRunner for DeadLetterSlots {
        fn call<'a>(
            &'a self,
            _: &'a Viewer,
            name: &'a str,
            _: Value,
        ) -> ComponentFuture<'a, LiveResult<Value>> {
            Box::pin(async move {
                match name {
                    "ops.dead_letters.access" => Ok(json!(["list", "view"])),
                    "ops.dead_letters.list" => Ok(json!({
                        "data": [
                            {"id": "dl-1", "name": "mail", "failed_at": "2026-12-10T01:00:00Z"},
                            {"id": "dl-2", "name": "sync", "failed_at": "2026-12-10T02:00:00Z"}
                        ],
                        "meta": {"has_more": false, "next_cursor": null}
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
                name != "ops.dead_letters.list",
            ))
        }

        fn as_any(&self) -> &dyn Any {
            self
        }
    }

    let runtime = LivecellRuntime::default();
    assert!(runtime.set_procedure_runner(Arc::new(DeadLetterSlots)));
    runtime
        .page("/dead-letters", || ListPage::make(page()))
        .unwrap();

    let mut mounted = runtime.test("/dead-letters", operator()).await.unwrap();
    mounted
        .set(
            "field:$table.dead-letters.selected",
            json!(["dl-1", "dl-2"]),
        )
        .sync()
        .await
        .unwrap();
    // 行内与批量弹窗关着时只有外壳，全部记为打开后才有面板文案。
    let open: Vec<String> = mounted
        .html()
        .split("data-livecell-model=\"")
        .skip(1)
        .filter_map(|rest| rest.split('"').next())
        .filter(|marker| marker.starts_with("field:$ui:modal:"))
        .map(str::to_owned)
        .collect();
    for marker in open {
        mounted.set(marker, true);
    }
    mounted.sync().await.unwrap();
    let html = crate::fly::strip_kx_anchors(mounted.html());
    assert!(
        html.contains("data-livecell-click=\"$table.dead-letters.$reload\""),
        "{html}"
    );
    assert!(html.contains("Refresh</button>"), "{html}");
    assert!(html.contains("Replay this dead letter?"), "{html}");
    assert!(html.contains("Purge this dead letter?"), "{html}");
    assert!(html.contains("Replay these dead letters?"), "{html}");
    assert!(html.contains("Purge these dead letters?"), "{html}");
    // 每行只有「重放」是气泡；「清除」不可撤销，行内与批量都是 Modal。
    assert_eq!(html.matches("role=\"alertdialog\"").count(), 2, "{html}");
    assert_eq!(html.matches("kxed-modal-panel").count(), 4, "{html}");
    // 按风险定色：重放立即触发外部动作用 warning，清除不可恢复用 danger。
    let trigger = |label: &str| {
        let at = html
            .find(label)
            .unwrap_or_else(|| panic!("{label}: {html}"));
        let open = html[..at].rfind("<button").expect("button open");
        html[open..at].to_owned()
    };
    assert!(trigger(">Replay<").contains("kxed-color-warning"), "{html}");
    assert!(trigger(">Purge<").contains("kxed-color-danger"), "{html}");
    super::assert_csp_subset(&html);
}
