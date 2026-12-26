//! `in_more_menu` 的 Record 动作：列表行内与详情页头都始终收进「More」，未标记的动作照常平铺。

use crate::fly::panel::{Panel, PanelAccess};
use crate::fly::resource::{
    ActionScope, ResourceAccess, ResourceAction, ResourceContract, ResourceError, ResourceOperation,
};
use crate::sdui::table::{MemoryRecords, RecordSource, TableQuery, TableState};
use crate::sdui::{LivecellRuntime, RecordPage, Schema, Table, TextColumn, TextInput, Viewer};
use serde_json::{Value, json};
use std::sync::Arc;

struct AllowAll;

impl PanelAccess for AllowAll {
    async fn allows(&self, _: &str, _: &Viewer, _: &str) -> Result<bool, String> {
        Ok(true)
    }
}

#[derive(Clone)]
struct Apps;

impl ResourceContract for Apps {
    type Record = Value;
    type Id = u64;

    fn label() -> String {
        "App".to_owned()
    }

    fn form() -> Schema {
        Schema::new().component(TextInput::make("title"))
    }

    fn table(state: &TableState) -> Table {
        Table::make(state).column(TextColumn::make("title"))
    }

    fn actions(&self) -> Vec<ResourceAction> {
        let action = |name: &'static str, label: &'static str| {
            ResourceAction::new(name, ActionScope::Record).configure(move |a| a.label(label))
        };
        vec![
            action("enable", "Enable").in_more_menu(),
            action("retire", "Retire"),
            action("disable", "Disable").in_more_menu(),
        ]
    }

    async fn access(&self, _: &Viewer, _: Option<&u64>) -> Result<ResourceAccess, ResourceError> {
        // 只读资源：行内是「查看」、Retire 与「More」，正好占满默认 3 个平铺名额。
        Ok(ResourceAccess::none()
            .allow(ResourceOperation::List)
            .allow(ResourceOperation::View))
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
        Ok(MemoryRecords::new([json!({"id": 1, "title": "App 1"})])
            .load(query)
            .await?)
    }

    async fn find(&self, _: &Viewer, id: &u64) -> Result<Value, ResourceError> {
        Ok(json!({"id": id, "title": "App 1"}))
    }
}

#[tokio::test]
async fn in_more_menu_actions_always_fold_and_the_rest_stay_inline() {
    let runtime = LivecellRuntime::default();
    Panel::new("admin", "/admin", Arc::new(AllowAll))
        .resource(Apps)
        .register(&runtime)
        .expect("register panel");
    let page = runtime
        .test("/admin/app", Viewer::authenticated("alice"))
        .await
        .expect("mount");
    let html = crate::fly::strip_kx_anchors(page.html());
    let row = &html[html.find("data-livecell-key=\"row:1\"").expect("row 1")..];
    let row = &row[..row.find("</tr>").expect("row end")];
    let panel = row.find("kxed-menu-panel").expect("row More menu");
    let (inline, menu) = row.split_at(panel);
    assert!(inline.contains(">Retire"), "{row}");
    assert!(!menu.contains(">Retire"), "{row}");
    for label in [">Enable", ">Disable"] {
        assert!(menu.contains(label), "{label} not in menu: {row}");
        assert!(!inline.contains(label), "{label} inline: {row}");
    }
    assert_eq!(menu.matches("role=\"menuitem\"").count(), 2, "{row}");
}

#[tokio::test]
async fn in_more_menu_actions_also_fold_in_the_view_page_header() {
    let runtime = LivecellRuntime::default();
    Panel::new("admin", "/admin", Arc::new(AllowAll))
        .resource(Apps)
        .register(&runtime)
        .expect("register panel");
    let page = runtime
        .test("/admin/app/1", Viewer::authenticated("alice"))
        .await
        .expect("mount");
    let html = crate::fly::strip_kx_anchors(page.html());
    let start = html
        .find("kxed-resource-page-actions")
        .expect("header actions");
    let end = html.find("kxed-resource-page-body").expect("page body");
    let header = &html[start..end];
    let panel = header
        .find("id=\"kxed-menu-resource-page-header\"")
        .expect("header More menu");
    let (inline, menu) = header.split_at(panel);
    assert!(inline.contains(">Retire"), "{header}");
    assert!(!menu.contains(">Retire"), "{header}");
    for label in [">Enable", ">Disable"] {
        assert!(menu.contains(label), "{label} not in menu: {header}");
        assert!(!inline.contains(label), "{label} inline: {header}");
    }
}
