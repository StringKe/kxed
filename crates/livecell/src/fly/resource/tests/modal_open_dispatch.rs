//! 经运行时分发打开动作弹窗：`options_async` 的选项要出现在渲染结果里，重挂与详情页子表同样如此。

use super::modals::markers;
use crate::fly::resource::{
    ActionScope, EmbeddedRelation, ListPage, ResourceAccess, ResourceAction, ResourceContract,
    ResourceError, ResourceRoutes, ViewContent, ViewPage, ViewTab,
};
use crate::sdui::table::{MemoryRecords, RecordPage, RecordSource, TableQuery};
use crate::sdui::{
    LivecellRuntime, RemoteOptionsPage, Schema, Select, SelectOption, TextInput, Viewer,
};
use serde_json::{Value, json};

#[derive(Clone)]
struct Tickets;

impl ResourceContract for Tickets {
    type Record = Value;
    type Id = u64;

    fn label() -> String {
        "工单".to_owned()
    }

    fn form() -> Schema {
        Schema::new().component(TextInput::make("title"))
    }

    fn record_value(record: &Value) -> Value {
        record.clone()
    }

    fn actions(&self) -> Vec<ResourceAction> {
        vec![
            ResourceAction::new("assign", ActionScope::Record).quick_edit((
                Select::make("assignee").options_async(|_| async {
                    Ok(vec![
                        SelectOption::new("u1", "候选甲"),
                        SelectOption::new("u2", "候选乙"),
                    ])
                }),
                Select::make("reviewer").remote_options(|_| async {
                    Ok::<_, ResourceError>(RemoteOptionsPage::new(
                        [
                            SelectOption::new("r1", "复核甲"),
                            SelectOption::new("r2", "复核乙"),
                        ],
                        false,
                    ))
                }),
            )),
        ]
    }

    async fn access(&self, _: &Viewer, _: Option<&u64>) -> Result<ResourceAccess, ResourceError> {
        Ok(ResourceAccess::all())
    }

    async fn authorize_action(
        &self,
        _: &Viewer,
        _: &str,
        _: Option<&u64>,
    ) -> Result<bool, ResourceError> {
        Ok(true)
    }

    async fn list(&self, _: &Viewer, query: &TableQuery) -> Result<RecordPage, ResourceError> {
        let rows = vec![json!({"id": 1, "title": "first", "assignee": "u2", "reviewer": "r2"})];
        Ok(MemoryRecords::new(rows).load(query).await?)
    }
}

#[derive(Clone)]
struct Teams;

impl ResourceContract for Teams {
    type Record = Value;
    type Id = u64;

    fn label() -> String {
        "团队".to_owned()
    }

    fn routes() -> ResourceRoutes {
        ResourceRoutes::new("/teams")
    }

    fn form() -> Schema {
        Schema::new().component(TextInput::make("name"))
    }

    fn view_content(&self, _: &Value) -> Option<ViewContent> {
        Some(ViewContent::new().tab(ViewTab::new("work", "工作").relation("tickets")))
    }

    async fn access(&self, _: &Viewer, _: Option<&u64>) -> Result<ResourceAccess, ResourceError> {
        Ok(ResourceAccess::all())
    }

    async fn find(&self, _: &Viewer, id: &u64) -> Result<Value, ResourceError> {
        Ok(json!({"id": id, "name": "one"}))
    }
}

fn runtime() -> LivecellRuntime {
    let runtime = LivecellRuntime::default();
    runtime.set_recovery_enabled(true);
    runtime
        .page("/tickets", || ListPage::make(Tickets))
        .expect("list route");
    runtime
        .page("/teams/{id}", || {
            ViewPage::make(Teams).relations(vec![EmbeddedRelation::configured(
                "tickets",
                "工单",
                |_: u64| ListPage::make(Tickets),
            )])
        })
        .expect("view route");
    runtime
}

#[tokio::test]
async fn opening_an_action_modal_renders_async_options() {
    let runtime = runtime();
    for path in ["/tickets", "/teams/1?tab=work"] {
        let mut page = runtime.test(path, Viewer::anonymous()).await.unwrap();
        page.assert_dont_see("候选乙");
        let marker = markers(page.html(), "assign")
            .pop()
            .unwrap_or_else(|| panic!("{path}: {}", page.html()));
        page.set(marker.clone(), true).sync().await.unwrap();
        page.assert_see("候选甲");
        assert_selected(page.html(), "候选乙");
        // 远程下拉是可搜索单选，已选名称写在触发输入框的 placeholder 上。
        page.assert_see("复核甲");
        assert!(page.html().contains("placeholder=\"复核乙\""));

        let remounted = page
            .set(marker, true)
            .remount_on(&runtime, path)
            .await
            .unwrap();
        remounted.assert_see("候选甲");
        assert_selected(remounted.html(), "候选乙");
        remounted.assert_see("复核甲");
        assert!(remounted.html().contains("placeholder=\"复核乙\""));
    }
}

/// 触发键上显示的已选名称。
fn assert_selected(html: &str, label: &str) {
    let shown = html
        .split("data-livecell-selected-label=\"")
        .skip(1)
        .any(|rest| {
            rest.split("</span>")
                .next()
                .is_some_and(|s| s.contains(label))
        });
    assert!(shown, "{label} is not the selected label: {html}");
}
