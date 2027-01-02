//! 经运行时分发打开动作弹窗：`options_async` 的选项要出现在渲染结果里，重挂与详情页子表同样如此。

use super::modals::markers;
use crate::fly::resource::{
    ActionScope, EmbeddedRelation, ListPage, ResourceAccess, ResourceAction, ResourceContract,
    ResourceError, ResourceRoutes, ViewContent, ViewPage, ViewTab,
};
use crate::sdui::table::{MemoryRecords, RecordPage, RecordSource, TableQuery};
use crate::sdui::{
    LivecellRuntime, Modal, RemoteOptionsPage, Schema, Select, SelectOption, TextInput, Viewer,
    modal_field, modal_open_field,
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

#[derive(Clone)]
struct Listings;

impl ResourceContract for Listings {
    type Record = Value;
    type Id = u64;

    fn label() -> String {
        "收录".to_owned()
    }

    fn form() -> Schema {
        Schema::new().component(TextInput::make("region"))
    }

    fn record_value(record: &Value) -> Value {
        record.clone()
    }

    fn actions(&self) -> Vec<ResourceAction> {
        let region = Select::make("region").live().options_async(|_| async {
            Ok(["br", "mx", "pe"]
                .map(|code| SelectOption::new(code, format!("市场-{code}")))
                .to_vec())
        });
        let platform = Select::make("platform")
            .depends_on("region")
            .options_async_with(|input| async move {
                let region = input.get_str("region").unwrap_or("none").to_owned();
                Ok(["a", "b"]
                    .map(|slot| {
                        SelectOption::new(
                            format!("{region}_{slot}"),
                            format!("平台-{region}-{slot}"),
                        )
                    })
                    .to_vec())
            });
        let drawer = Modal::make("编辑收录")
            .slide_over()
            .fill_from_record()
            .schema(Schema::new().component(region).component(platform));
        vec![
            ResourceAction::new("relist", ActionScope::Record)
                .configure(|action| action.label("编辑").modal(drawer)),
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
        let rows = vec![
            json!({"id": 1, "region": "br", "platform": "br_b"}),
            json!({"id": 2, "region": "pe", "platform": "pe_b"}),
        ];
        Ok(MemoryRecords::new(rows).load(query).await?)
    }
}

/// 以 `marker` 为开合字段的那一个抽屉的 html，不含页尾序列化的 store。
fn drawer_of<'a>(html: &'a str, marker: &str) -> &'a str {
    html.split("<script")
        .next()
        .unwrap_or_default()
        .split("class=\"kxed-drawer-scope\"")
        .skip(1)
        .find(|scope| scope.contains(marker))
        .unwrap_or_else(|| panic!("no drawer bound to {marker}: {html}"))
}

#[tokio::test]
async fn opening_a_slide_over_loads_its_own_async_options_and_follows_dependencies() {
    let runtime = LivecellRuntime::default();
    runtime.set_recovery_enabled(true);
    runtime
        .page("/listings", || ListPage::make(Listings))
        .expect("list route");
    let mut page = runtime
        .test("/listings", Viewer::anonymous())
        .await
        .unwrap();
    page.assert_dont_see("市场-br");
    let [first, second] = ["1", "2"].map(|id| {
        format!(
            "field:{}",
            modal_open_field(&format!("$resource.action.relist:{id}"))
        )
    });

    page.set(first.clone(), true).sync().await.unwrap();
    let opened = drawer_of(page.html(), &first);
    assert_selected(opened, "市场-br");
    assert_selected(opened, "平台-br-b");
    assert!(opened.contains("平台-br-a"), "{opened}");

    let region = format!(
        "field:{}",
        modal_field("$resource.action.relist:1", "region")
    );
    page.set(region, "mx").sync().await.unwrap();
    let changed = drawer_of(page.html(), &first);
    assert!(changed.contains("平台-mx-a"), "{changed}");
    assert!(!changed.contains("平台-br-a"), "{changed}");

    page.set(first.clone(), false).sync().await.unwrap();
    page.set(second.clone(), true).sync().await.unwrap();
    let other = drawer_of(page.html(), &second);
    assert_selected(other, "市场-pe");
    assert_selected(other, "平台-pe-b");
    assert!(!other.contains("平台-mx"), "{other}");

    page.set(second.clone(), false).sync().await.unwrap();
    page.set(first.clone(), true).sync().await.unwrap();
    let reopened = drawer_of(page.html(), &first);
    assert_selected(reopened, "市场-br");
    assert_selected(reopened, "平台-br-b");
    page.set(first, false).sync().await.unwrap();

    let remounted = page
        .set(second.clone(), true)
        .remount_on(&runtime, "/listings")
        .await
        .unwrap();
    assert_selected(drawer_of(remounted.html(), &second), "平台-pe-b");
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
