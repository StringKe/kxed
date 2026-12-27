//! `query_link` 动作：列表页头的链接带声明里的固定参数与表格当前查询，筛选、搜索、排序变化后 `href` 跟着变，分页不带；放行照常经 `authorize_action`。

use crate::fly::panel::{Panel, PanelAccess};
use crate::fly::resource::{
    ActionScope, ResourceAccess, ResourceAction, ResourceContract, ResourceError,
};
use crate::sdui::table::{FilterOption, MemoryRecords, RecordSource, TableQuery, TableState};
use crate::sdui::{
    LiveTest, LivecellRuntime, RecordPage, Schema, SelectFilter, Table, TextColumn, Viewer,
};
use serde_json::{Value, json};
use std::sync::Arc;

struct AllowAll;

impl PanelAccess for AllowAll {
    async fn allows(&self, _: &str, _: &Viewer, _: &str) -> Result<bool, String> {
        Ok(true)
    }
}

/// `extra` 是链接之外的页面动作数，用来把它挤进「More」菜单。
#[derive(Clone)]
struct Payouts {
    allowed: bool,
    extra: usize,
}

impl ResourceContract for Payouts {
    type Record = Value;
    type Id = u64;

    fn label() -> String {
        "Payouts".to_owned()
    }

    fn form() -> Schema {
        Schema::new()
    }

    fn table(state: &TableState) -> Table {
        Table::make(state)
            .searchable()
            .filter(
                SelectFilter::make("status").options(["paid", "failed"].map(FilterOption::plain)),
            )
            .column(TextColumn::make("title").sortable().searchable())
    }

    fn actions(&self) -> Vec<ResourceAction> {
        (0..self.extra)
            .map(|index| ResourceAction::page(format!("extra{index}")))
            .chain([ResourceAction::page("export")
                .configure(|a| a.label("Export payouts"))
                .query_link("/downloads/payouts?tz=Asia/Dubai")])
            .collect()
    }

    async fn access(&self, _: &Viewer, _: Option<&u64>) -> Result<ResourceAccess, ResourceError> {
        Ok(ResourceAccess::all())
    }

    async fn authorize_action(
        &self,
        _: &Viewer,
        action: &str,
        _: Option<&u64>,
    ) -> Result<bool, ResourceError> {
        Ok(action != "export" || self.allowed)
    }

    async fn list(&self, _: &Viewer, query: &TableQuery) -> Result<RecordPage, ResourceError> {
        let rows = (1..=30).map(|id| {
            let status = if id % 2 == 0 { "paid" } else { "failed" };
            json!({"id": id, "title": format!("Payout {id}"), "status": status})
        });
        Ok(MemoryRecords::new(rows).load(query).await?)
    }

    async fn find(&self, _: &Viewer, id: &u64) -> Result<Value, ResourceError> {
        Ok(json!({"id": id, "title": "Payout", "status": "paid"}))
    }
}

fn runtime(allowed: bool, extra: usize) -> LivecellRuntime {
    let runtime = LivecellRuntime::default();
    Panel::new("admin", "/", Arc::new(AllowAll))
        .resource(Payouts { allowed, extra })
        .register(&runtime)
        .expect("register panel");
    runtime
}

async fn open<'a>(runtime: &'a LivecellRuntime, path: &str) -> LiveTest<'a> {
    runtime
        .test(path, Viewer::authenticated("alice"))
        .await
        .expect("mount")
}

/// 导出链接的开标签；页面上没有时是 `None`。
fn link(page: &LiveTest<'_>) -> Option<String> {
    let html = page.html();
    let at = html.find("href=\"/downloads/payouts")?;
    let start = html[..at].rfind("<a").expect("anchor");
    let end = at + html[at..].find('>').expect("anchor end");
    Some(html[start..end].replace("&amp;", "&"))
}

fn href(page: &LiveTest<'_>) -> String {
    let tag = link(page).expect("export link");
    let href = tag.split_once("href=\"").expect("href").1;
    href.split_once('"').expect("href end").0.to_owned()
}

#[tokio::test]
async fn the_header_link_follows_filters_search_and_sort_without_pagination() {
    let runtime = runtime(true, 0);
    let mut page = open(&runtime, "/payouts?payouts_page=2&payouts_per_page=10").await;

    let tag = link(&page).expect("export link");
    let toolbar = page.html().find("kxed-table-toolbar\"").expect("toolbar");
    let at = page.html().find("href=\"/downloads").expect("export link");
    assert!(at < toolbar, "the link belongs to the page header");
    assert!(tag.contains("target=\"_blank\""), "{tag}");
    assert!(!tag.contains("data-livecell-navigate"), "{tag}");
    assert_eq!(href(&page), "/downloads/payouts?tz=Asia/Dubai");

    page.set("field:$table.payouts.f_status", "paid")
        .sync()
        .await
        .expect("filter");
    assert_eq!(
        href(&page),
        "/downloads/payouts?tz=Asia/Dubai&payouts_f_status=paid"
    );
    let sent = serde_json::to_string(page.effects()).expect("effects");
    assert!(
        sent.contains("/downloads/payouts?tz=Asia/Dubai&amp;payouts_f_status=paid"),
        "the browser must receive the new address: {sent}"
    );

    page.set("field:$table.payouts.search", "Payout")
        .sync()
        .await
        .expect("search");
    let searched = href(&page);
    assert!(searched.contains("payouts_f_status=paid"), "{searched}");
    assert!(searched.contains("payouts_search=Payout"), "{searched}");

    let sorted = open(&runtime, "/payouts?payouts_sort=title&payouts_dir=desc").await;
    let sorted = href(&sorted);
    assert!(sorted.contains("payouts_sort=title"), "{sorted}");
    assert!(sorted.contains("payouts_dir=desc"), "{sorted}");
}

#[tokio::test]
async fn the_link_needs_the_action_grant_and_a_table() {
    let denied = runtime(false, 0);
    assert_eq!(link(&open(&denied, "/payouts").await), None);

    let allowed = runtime(true, 0);
    assert_eq!(link(&open(&allowed, "/payouts/1").await), None);
}

/// 快照过期时表格已不知道原来的条件，链接照样给出会下载整表。
#[tokio::test]
async fn an_expired_filter_snapshot_hides_the_link() {
    let runtime = runtime(true, 0);
    let page = open(&runtime, "/payouts?payouts_fref=missing").await;
    assert_eq!(link(&page), None);
}

#[tokio::test]
async fn an_overflowing_link_moves_into_the_more_menu() {
    let runtime = runtime(true, 4);
    let page = open(&runtime, "/payouts?payouts_f_status=paid").await;
    let tag = link(&page).expect("export link");
    assert!(tag.contains("role=\"menuitem\""), "{tag}");
    assert!(href(&page).ends_with("&payouts_f_status=paid"), "{tag}");
}

#[test]
#[should_panic(expected = "query_link() only applies to ActionScope::Page")]
fn query_link_on_a_record_action_fails_loud() {
    let _ = ResourceAction::new("export", ActionScope::Record).query_link("/downloads/payouts");
}
