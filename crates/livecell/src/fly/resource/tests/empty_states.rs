//! 列表的两种空：没有任何记录与筛选为空都留在表格里，页头新建键、工具条与表头照常渲染，前者说明还没有记录，后者给清除筛选；
//! 没有新建权限时说明不提新增；句子不代入导航用的复数标签。无权行带回上一级，列表在根路径时去账户页。

use super::states::mount;
use super::support::Notes;
use crate::fly::{
    ListPage, ResourceAccess, ResourceContract, ResourceError, ResourceOperation, ResourceRoutes,
};
use crate::sdui::schema::Schema;
use crate::sdui::table::{
    MemoryRecords, RecordPage, RecordSource, SelectFilter, Table, TableQuery, TableState,
};
use crate::sdui::{LivecellRuntime, PageLanguage, TextColumn, Viewer};
use serde_json::{Value, json};

#[tokio::test]
async fn an_empty_list_without_filters_keeps_the_table_and_header_create() {
    let html = mount(&Notes::with_rows(0), "/notes", None).await;
    assert!(html.contains("<table"), "{html}");
    for class in ["class=\"kxed-table-scroll\"", "class=\"kxed-table\""] {
        let tag = html.split('<').find(|tag| tag.contains(class));
        assert!(
            tag.is_some_and(|tag| tag.contains("aria-label=\"All Notes\"")),
            "没有 caption 时表格取标题带的标题作名称：{html}"
        );
    }
    assert!(html.contains("data-state=\"empty\""), "{html}");
    assert!(html.contains("Nothing here yet"), "{html}");
    assert!(
        html.contains("New records appear here once they are added."),
        "{html}"
    );
    assert!(html.contains("kxed-table-search"), "搜索框照常渲染：{html}");
    assert!(!html.contains("No matching records"), "{html}");
    assert!(!html.contains("Clear filters"), "{html}");
    assert!(!html.contains("data-status="), "{html}");
    assert_eq!(
        html.matches("href=\"/notes/create\"").count(),
        1,
        "页头新建键照常渲染，表体空态不再放第二个：{html}"
    );
}

/// 表头的列集合不随结果为空而变：操作列在有记录与无记录时都在。
#[tokio::test]
async fn an_empty_result_keeps_the_header_columns_of_a_populated_list() {
    fn header_cells(html: &str) -> Vec<&str> {
        let head = &html[html.find("<thead").expect("thead")..];
        let head = &head[..head.find("</thead>").expect("end of thead")];
        head.match_indices("<th ")
            .map(|(at, _)| &head[at..])
            .collect()
    }
    let seeded = || {
        let notes = Notes::seed();
        for id in [1, 2] {
            notes.allow_action("rename_selected", Some(id), true);
        }
        notes
    };
    let populated = mount(&seeded(), "/notes", None).await;
    let empty = mount(&Notes::with_rows(0), "/notes", None).await;
    let count = header_cells(&populated).len();
    assert!(count >= 2, "{populated}");
    assert_eq!(header_cells(&empty).len(), count, "{empty}");
    for len in [1, 4, 16, 64] {
        let query = format!("notes_s_title={}", "z".repeat(len));
        let searched = mount(&seeded(), "/notes", Some(&query)).await;
        assert_eq!(header_cells(&searched).len(), count, "{searched}");
        assert!(searched.contains("Clear filters"));
    }
    assert!(
        header_cells(&empty)
            .iter()
            .any(|cell| cell.contains("data-kxed-table-actions")),
        "{empty}"
    );
}

#[tokio::test]
async fn without_create_access_the_empty_state_does_not_promise_adding() {
    let notes = Notes::with_rows(0);
    notes.set_access(
        ResourceAccess::none()
            .allow(ResourceOperation::List)
            .allow(ResourceOperation::View),
    );
    let html = mount(&notes, "/notes", None).await;
    assert!(html.contains("Nothing here yet"), "{html}");
    assert!(
        html.contains("Records appear here when there are any."),
        "{html}"
    );
    assert!(!html.contains("once they are added"), "{html}");
    assert!(!html.contains("/notes/create"), "{html}");
}

#[tokio::test]
async fn a_filtered_empty_list_keeps_the_table_and_offers_clearing_filters() {
    let html = mount(&Notes::seed(), "/notes", Some("notes_s_title=zzz")).await;
    assert!(html.contains("<table"), "{html}");
    assert!(html.contains("data-state=\"empty\""), "{html}");
    assert!(html.contains("No matching records"), "{html}");
    assert!(html.contains("Clear filters"), "{html}");
    assert!(!html.contains("class=\"kxed-empty\""), "{html}");
    assert!(!html.contains("Nothing here yet"), "{html}");
    assert!(
        html.contains("/notes/create"),
        "不是首次使用时页头保留新建键：{html}"
    );
}

/// 只有已关闭工单的列表，`table_defaults` 初始筛出未关闭的；`ADJUSTABLE` 决定表格有没有登记 status 筛选器，登记时另给空态说明。
struct Tickets<const ADJUSTABLE: bool>;

impl<const ADJUSTABLE: bool> ResourceContract for Tickets<ADJUSTABLE> {
    type Record = Value;
    type Id = u64;

    fn label() -> String {
        "Ticket".to_owned()
    }

    fn table(state: &TableState) -> Table {
        let table = Table::make(state).column(TextColumn::make("title"));
        match ADJUSTABLE {
            true => table.filter(SelectFilter::make("status")),
            false => table,
        }
    }

    fn table_defaults() -> TableQuery {
        TableQuery::new().with_filter("status", json!("open"))
    }

    fn empty_description(_page: &impl PageLanguage) -> Option<String> {
        ADJUSTABLE.then(|| "Closed tickets are under another status.".to_owned())
    }

    fn form() -> Schema {
        Schema::new()
    }

    async fn access(&self, _: &Viewer, _: Option<&u64>) -> Result<ResourceAccess, ResourceError> {
        Ok(ResourceAccess::all())
    }

    async fn list(&self, _: &Viewer, query: &TableQuery) -> Result<RecordPage, ResourceError> {
        let rows = vec![json!({"id": 1, "title": "Printer jam", "status": "closed"})];
        Ok(MemoryRecords::new(rows).load(query).await?)
    }

    async fn find(&self, _: &Viewer, _: &u64) -> Result<Value, ResourceError> {
        Err(ResourceError::not_found("Ticket not found"))
    }
}

async fn mount_tickets<const ADJUSTABLE: bool>(query: Option<&str>) -> String {
    let runtime = LivecellRuntime::default();
    let routes = ResourceRoutes::new("/tickets");
    runtime
        .page("/tickets", move || {
            ListPage::with_routes(Tickets::<ADJUSTABLE>, routes.clone())
        })
        .expect("tickets route");
    let mounted = runtime.mount("/tickets", query, Viewer::anonymous()).await;
    mounted.expect("mount tickets").html
}

/// 登记了筛选器的默认筛选没动过时，不算用户加的条件：为空时用资源自己的说明。改成别的值才说没有匹配，清除筛选回到默认值。
#[tokio::test]
async fn an_empty_list_offers_clearing_only_after_a_default_filter_is_changed() {
    let untouched = mount_tickets::<true>(None).await;
    assert!(untouched.contains("data-state=\"empty\""), "{untouched}");
    assert!(
        untouched.contains("Closed tickets are under another status."),
        "{untouched}"
    );
    assert!(!untouched.contains("No matching records"), "{untouched}");
    assert!(!untouched.contains("Clear filters"), "{untouched}");

    let changed = mount_tickets::<true>(Some("tickets_f_status=stuck")).await;
    assert!(changed.contains("No matching records"), "{changed}");
    assert!(!changed.contains("Closed tickets are under"), "{changed}");
    assert!(changed.contains("Clear filters"), "{changed}");
    assert!(changed.contains("href=\"/tickets\""), "{changed}");
    assert!(!changed.contains("tickets_f_status=\""), "{changed}");
}

/// 没登记筛选器的默认筛选是 Resource 声明的列表范围，URL 改不了：范围内为空说明还没有记录，没有可清的筛选。
#[tokio::test]
async fn an_empty_list_under_a_fixed_default_scope_has_no_filters_to_clear() {
    let html = mount_tickets::<false>(None).await;
    assert!(html.contains("Nothing here yet"), "{html}");
    assert!(html.contains("<table"), "{html}");
    assert!(!html.contains("Clear filters"), "{html}");
}

/// 只读死信列表自己命名首次使用的空态。
struct DeadLetters;

impl ResourceContract for DeadLetters {
    type Record = Value;
    type Id = u64;

    fn label() -> String {
        "Dead letter".to_owned()
    }

    fn empty_heading(_page: &impl PageLanguage) -> Option<String> {
        Some("No dead letters".to_owned())
    }

    fn empty_description(_page: &impl PageLanguage) -> Option<String> {
        Some("Tasks that exhaust their retries land here.".to_owned())
    }

    fn form() -> Schema {
        Schema::new()
    }

    async fn access(&self, _: &Viewer, _: Option<&u64>) -> Result<ResourceAccess, ResourceError> {
        Ok(ResourceAccess::none().allow(ResourceOperation::List))
    }

    async fn list(&self, _: &Viewer, query: &TableQuery) -> Result<RecordPage, ResourceError> {
        Ok(MemoryRecords::new(Vec::new()).load(query).await?)
    }

    async fn find(&self, _: &Viewer, _: &u64) -> Result<Value, ResourceError> {
        Err(ResourceError::not_found("Dead letter not found"))
    }
}

#[tokio::test]
async fn an_empty_list_uses_the_heading_and_description_its_resource_names() {
    let runtime = LivecellRuntime::default();
    runtime
        .page("/dead", || {
            ListPage::with_routes(DeadLetters, ResourceRoutes::new("/dead"))
        })
        .expect("dead letter route");
    let html = runtime
        .mount("/dead", None, Viewer::anonymous())
        .await
        .expect("mount dead letters")
        .html;
    let empty = from_marker(&html, "data-state=\"empty\"");
    assert!(empty.contains("No dead letters"), "{html}");
    assert!(
        empty.contains("Tasks that exhaust their retries land here."),
        "{html}"
    );
    assert!(!html.contains("Nothing here yet"), "{html}");
    assert!(!html.contains("Records appear here"), "{html}");
}

async fn mount_root(notes: &Notes, account: Option<&str>) -> String {
    let runtime = LivecellRuntime::default();
    let list = notes.clone();
    let account = account.map(str::to_string);
    runtime
        .page("/", move || {
            let page = ListPage::with_routes(list.clone(), ResourceRoutes::new("/"));
            match &account {
                Some(account) => page.account_url(account.clone()),
                None => page,
            }
        })
        .expect("root list route");
    runtime
        .mount("/", None, Viewer::anonymous())
        .await
        .expect("mount root list")
        .html
}

fn from_marker<'a>(html: &'a str, marker: &str) -> &'a str {
    &html[html.find(marker).expect(marker)..]
}

#[tokio::test]
async fn a_withheld_top_level_list_offers_the_way_back_home() {
    let notes = Notes::seed();
    notes.deny_loads();
    let html = mount(&notes, "/notes", None).await;
    let row = from_marker(&html, "data-state=\"forbidden\"");
    assert!(
        row.contains("href=\"/\"") && row.contains("Back to home"),
        "{html}"
    );
    assert!(!row.contains("Up one level"), "{html}");
}

#[tokio::test]
async fn a_list_at_the_root_sends_a_denied_viewer_to_the_account_page() {
    let notes = Notes::seed();
    notes.deny_loads();
    let html = mount_root(&notes, Some("/account/profile")).await;
    let row = from_marker(&html, "data-state=\"forbidden\"");
    assert!(
        row.contains("href=\"/account/profile\"") && row.contains("Return to your account"),
        "{html}"
    );
    assert!(!html.contains("Up one level"), "{html}");

    notes.set_access(ResourceAccess::none());
    let html = mount_root(&notes, Some("/account/profile")).await;
    assert!(html.contains("data-status=\"403\""), "{html}");
    let extra = from_marker(&html, "kxed-result-extra");
    assert!(extra.contains("href=\"/account/profile\""), "{html}");
    // 账户页不是 Livecell page：出口整页跳转，不带站内导航标记。
    assert!(!extra.contains("data-livecell-navigate"), "{html}");

    let html = mount_root(&notes, None).await;
    let extra = from_marker(&html, "kxed-result-extra");
    assert!(!extra.contains("Up one level"), "{html}");
    assert!(!extra.contains("Return to your account"), "{html}");
}
