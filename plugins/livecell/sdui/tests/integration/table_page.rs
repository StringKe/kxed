//! 表格页在真实 `LivecellRuntime` 上的端到端合同：页码、排序与筛选只从 URL 重建，
//! 首次 mount、Navigate 与换进程 Remount 三条入口因此渲染出同一批记录。

use kxed_livecell_sdui::*;
use serde_json::{json, Value};
use std::sync::Arc;

const PER_PAGE: u32 = 3;

fn rows() -> Vec<Value> {
    (1..=9)
        .map(|id| {
            json!({
                "id": id,
                "name": format!("row {id}"),
                "status": if id % 2 == 0 { "closed" } else { "open" },
                "team": {"name": format!("team {id}")},
            })
        })
        .collect()
}

/// 列表页：状态全部来自 URL，组件自身只持有取回的一页记录。`status` 与 `team.name`
/// 不是可排序、可筛选列，URL 与 wire 都不能拿它们驱动查询。
struct UsersPage {
    table: TableState,
}

impl Default for UsersPage {
    fn default() -> Self {
        let source = MemoryRecords::new(rows()).searchable(["name"]);
        let table = TableState::new("users", Arc::new(source))
            .with_defaults(TableQuery::new().with_per_page(PER_PAGE));
        let capabilities = users_table(&table).capabilities();
        Self {
            table: table.declare(capabilities),
        }
    }
}

fn users_table(state: &TableState) -> Table {
    Table::make(state)
        .caption("Users")
        .column(TextColumn::make("id").sortable())
        .column(TextColumn::make("name").sortable())
        .column(TextColumn::make("team.name").label("Team"))
        .searchable()
        .selectable()
}

impl LiveComponent for UsersPage {
    fn mount<'a>(&'a mut self, context: &'a mut MountContext<'_>) -> ComponentFuture<'a> {
        let path = context.path().to_string();
        let query = context.query().map(str::to_string);
        self.table.read_location(&path, query.as_deref());
        Box::pin(async move {
            self.table.load().await;
            Ok(())
        })
    }

    fn event<'a>(
        &'a mut self,
        event: ComponentEvent,
        context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async move {
            if self.table.handle(&event, context).await == TableEvent::Reload {
                self.table.sync_url(context);
            }
            Ok(())
        })
    }

    fn render(&self, context: RenderContext<'_>) -> Html {
        context.render(users_table(&self.table))
    }
}

fn runtime() -> LivecellRuntime {
    let runtime = LivecellRuntime::default();
    runtime.recovery(true);
    runtime.page("/users", UsersPage::default).unwrap();
    runtime
}

fn morph_html(message: &ServerMessage) -> &str {
    message
        .effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Morph { html, .. } => Some(html.as_str()),
            _ => None,
        })
        .expect("morph effect")
}

fn navigated_url(message: &ServerMessage) -> &str {
    message
        .effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Navigate { url } => Some(url.as_str()),
            _ => None,
        })
        .expect("navigate effect")
}

/// 渲染出的行文本，顺序即表格顺序。断言取自 HTML 而不是内部状态。
fn rendered_rows(html: &str) -> Vec<String> {
    html.split("data-livecell-key=\"row:")
        .skip(1)
        .map(|row| {
            let cell = row.split(">row ").nth(1).expect("name cell");
            format!("row {}", cell.split('<').next().expect("cell text"))
        })
        .collect()
}

fn navigate(page: &MountedPage, revision: u64, event_id: &str, url: &str) -> ClientMessage {
    ClientMessage {
        version: PROTOCOL_VERSION,
        connection: page.connection.clone(),
        page: page.page.clone(),
        guard: None,
        csrf: page.csrf.clone(),
        revision,
        event_id: event_id.to_string(),
        kind: ClientKind::Navigate,
        target: url.to_string(),
        payload: json!({}),
        updates: Vec::new(),
        calls: Vec::new(),
    }
}

#[tokio::test]
async fn mounting_a_paged_url_renders_that_page() {
    let runtime = runtime();
    let viewer = Viewer::anonymous();
    let mounted = runtime
        .mount("/users", Some("users_page=2"), viewer)
        .await
        .unwrap();
    let html = mounted.html.__rendered();

    assert_eq!(rendered_rows(html), ["row 4", "row 5", "row 6"]);
    assert!(html.contains("<caption>Users</caption>"));
    assert!(html.contains(
        "aria-current=\"page\" data-livecell-navigate=\"\" href=\"/users?users_page=2\">2</a>"
    ));
    assert!(html.contains("href=\"/users?users_sort=name&amp;users_dir=asc\">Name</a>"));
}

#[tokio::test]
async fn navigating_to_a_sorted_url_reloads_the_records_behind_it() {
    let runtime = runtime();
    let viewer = Viewer::anonymous();
    let mounted = runtime.mount("/users", None, viewer.clone()).await.unwrap();
    assert_eq!(
        rendered_rows(mounted.html.__rendered()),
        ["row 1", "row 2", "row 3"]
    );

    let url = "/users?users_sort=id&users_dir=desc";
    let response = runtime
        .handle(navigate(&mounted, mounted.revision, "n1", url), &viewer)
        .await
        .unwrap();

    assert_eq!(navigated_url(&response), url);
    let html = morph_html(&response);
    assert_eq!(rendered_rows(html), ["row 9", "row 8", "row 7"]);
    // 排序落在 id 上，Name 列头仍是未排序态，链接把 id 换成自己。
    assert!(html.contains("aria-sort=\"none\""));
    assert!(html.contains("href=\"/users?users_sort=name&amp;users_dir=asc\">Name</a>"));
    assert_ne!(response.page, mounted.page, "navigate 换到新的 page token");
}

#[tokio::test]
async fn a_sort_event_navigates_and_the_new_url_carries_the_query() {
    let runtime = runtime();
    let viewer = Viewer::anonymous();
    let mounted = runtime.mount("/users", None, viewer.clone()).await.unwrap();
    let mut sort = navigate(&mounted, mounted.revision, "s1", "field:$table.users.sort");
    sort.kind = ClientKind::Event;
    sort.payload = json!({"value": "id"});
    sort.updates = vec![ComponentUpdate {
        path: "field:$table.users.sort".to_string(),
        value: json!("id"),
    }];

    let response = runtime.handle(sort, &viewer).await.unwrap();

    assert_eq!(
        navigated_url(&response),
        "/users?users_sort=id&users_dir=asc"
    );
    assert_eq!(
        rendered_rows(morph_html(&response)),
        ["row 1", "row 2", "row 3"]
    );
}

#[tokio::test]
async fn remounting_a_full_url_on_a_fresh_incarnation_returns_the_same_page() {
    let owner = runtime();
    let viewer = Viewer::anonymous();
    let url = "/users?users_page=3&users_sort=name&users_dir=desc&users_search=row";
    let (path, query) = url.split_once('?').expect("query string");
    let mounted = owner
        .mount(path, Some(query), viewer.clone())
        .await
        .unwrap();
    let before = rendered_rows(mounted.html.__rendered());
    assert_eq!(before, ["row 3", "row 2", "row 1"]);

    // owner 消失：换一个 runtime incarnation 重挂，只带浏览器持有的完整 URL 与旧 page token。
    let survivor = runtime();
    let remounted = survivor
        .remount(
            ClientMessage {
                version: PROTOCOL_VERSION,
                connection: "stale-connection".to_string(),
                page: mounted.page.clone(),
                guard: None,
                csrf: "stale-csrf".to_string(),
                revision: 4,
                event_id: "r1".to_string(),
                kind: ClientKind::Remount,
                target: url.to_string(),
                payload: json!({}),
                updates: Vec::new(),
                calls: Vec::new(),
            },
            &viewer,
            None,
        )
        .await
        .unwrap();

    assert_eq!(rendered_rows(morph_html(&remounted.response)), before);
    assert!(morph_html(&remounted.response).contains("value=\"row\""));
}

/// 修复前 URL 上的 `status` 排序、筛选与 `team.name` 单列搜索都会进入查询，结果集变成空页，
/// 列头链接还把它们回显；wire 排序事件也会导航到 `users_sort=status`。
#[tokio::test]
async fn undeclared_query_keys_from_the_url_and_the_wire_are_dropped() {
    let runtime = runtime();
    let viewer = Viewer::anonymous();
    let probe = "users_sort=status&users_dir=desc&users_f_status=closed&users_s_team.name=team%209";
    let mounted = runtime
        .mount("/users", Some(probe), viewer.clone())
        .await
        .unwrap();
    let html = mounted.html.__rendered();
    assert_eq!(rendered_rows(html), ["row 1", "row 2", "row 3"]);
    assert!(!html.contains("users_f_status"));
    assert!(!html.contains("users_s_team.name"));
    assert!(!html.contains("users_sort=status"));

    let mut sort = navigate(&mounted, mounted.revision, "s1", "field:$table.users.sort");
    sort.kind = ClientKind::Event;
    sort.payload = json!({"value": "status"});
    sort.updates = vec![ComponentUpdate {
        path: "field:$table.users.sort".to_string(),
        value: json!("status"),
    }];
    let response = runtime.handle(sort, &viewer).await.unwrap();
    assert!(!response
        .effects
        .iter()
        .any(|effect| matches!(effect, Effect::Navigate { .. })));
}

/// 修复前全选只把意图 `{"$page": true}` 留在 store 与快照里，新 incarnation 的 `TableState`
/// 读不出 key，重挂后一行都没有选中。
#[tokio::test]
async fn a_page_selection_survives_a_remount_on_a_fresh_incarnation() {
    let owner = runtime();
    let viewer = Viewer::anonymous();
    let mounted = owner.mount("/users", None, viewer.clone()).await.unwrap();
    let target = "field:$table.users.selected";
    let mut select = navigate(&mounted, mounted.revision, "a1", target);
    select.kind = ClientKind::Event;
    select.payload = json!({"value": {"$page": true}});
    select.updates = vec![ComponentUpdate {
        path: target.to_string(),
        value: json!({"$page": true}),
    }];
    let selected = owner.handle(select, &viewer).await.unwrap();
    assert_eq!(selected.error, None);
    let html = morph_html(&selected);
    let marker = "data-livecell-store data-livecell-key=\"lc-store\">";
    let start = html.find(marker).expect("store snapshot") + marker.len();
    let end = start + html[start..].find("</script>").expect("snapshot end");
    let store: Value = serde_json::from_str(&html[start..end]).expect("snapshot is JSON");
    assert_eq!(store["$table"]["users"]["selected"], json!(["1", "2", "3"]));

    let mut remount = navigate(&mounted, 9, "r1", "/users");
    remount.kind = ClientKind::Remount;
    remount.updates = vec![ComponentUpdate {
        path: "field:$table".to_string(),
        value: store["$table"].clone(),
    }];
    let remounted = runtime().remount(remount, &viewer, None).await.unwrap();
    let html = morph_html(&remounted.response);
    assert_eq!(html.matches(" checked").count(), 3, "{html}");
    assert!(html.contains("aria-checked=\"true\""), "{html}");
}
