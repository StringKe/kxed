use super::Shipments;
use crate::action_positions::ActionPositions;
use crate::admin;
use kxed::plugins::livecell::{LivecellRuntime, Viewer};

fn runtime() -> LivecellRuntime {
    let runtime = LivecellRuntime::default();
    admin::register(
        &runtime,
        crate::notes::Notes::seed(),
        ActionPositions::seed(),
        Shipments::seed(),
    )
    .unwrap();
    runtime
}

#[kxed::tokio::test(flavor = "multi_thread")]
async fn list_has_the_advanced_filter_entry_and_wide_rows() {
    let runtime = runtime();
    let page = runtime
        .test("/shipments", Viewer::anonymous())
        .await
        .unwrap();
    let html = page.html();
    assert!(html.contains("Advanced search"), "高级搜索入口");
    assert!(html.contains("SHP-2050"), "第 10 条种子可见");
    assert!(html.contains("Northwind Freight"));
}

#[kxed::tokio::test(flavor = "multi_thread")]
async fn list_refresh_button_sits_in_the_query_form_actions() {
    let runtime = runtime();
    let page = runtime
        .test("/shipments", Viewer::anonymous())
        .await
        .unwrap();
    let html = page.html();
    let (before, actions) = html
        .split_once("kxed-query-filter-actions")
        .expect("查询表单操作行");
    assert!(actions.contains("Refresh"), "刷新键在操作行里");
    assert!(!before.contains("Refresh"), "工具条不再重复刷新键");
}

#[kxed::tokio::test(flavor = "multi_thread")]
async fn create_form_has_a_collapsed_section() {
    let runtime = runtime();
    let page = runtime
        .test("/shipments/create", Viewer::anonymous())
        .await
        .unwrap();
    let html = page.html();
    assert!(html.contains("简体中文"), "顶栏语言切换");
    assert!(html.contains("Customs and insurance"));
    assert!(html.contains("Delivery"));
    assert!(html.contains("collapsible"), "可折叠 Section");
}

#[kxed::tokio::test(flavor = "multi_thread")]
async fn detail_has_tabs_and_a_paged_child_table() {
    let runtime = runtime();
    let page = runtime
        .test("/shipments/1", Viewer::anonymous())
        .await
        .unwrap();
    let html = page.html();
    assert!(html.contains("Tracking events"), "页签标题");
    assert!(html.contains("role=\"tablist\""));
    assert!(html.contains("TRK"), "运单号");
    assert!(html.contains("Label created"), "第一页的事件");
    assert!(!html.contains("2026-03-04"), "第 13、14 条在第二页");
}
