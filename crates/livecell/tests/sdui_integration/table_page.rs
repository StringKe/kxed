//! 表格页在真实 `LivecellRuntime` 上的端到端合同：页码、排序与筛选只从 URL 重建，首次 mount、Navigate 与换进程 Remount 三条入口因此渲染出同一批记录。

use kxed_livecell::sdui::*;
use serde_json::{Value, json};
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

/// 列表页：状态全部来自 URL，组件自身只持有取回的一页记录。`status` 与 `team.name` 不是可排序、可筛选列，URL 与 wire 都不能拿它们驱动查询。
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
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        self.table.read_location(ctx.path(), ctx.query());
        self.table.load().await;
        Ok(())
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        if self.table.handle(&event, ctx).await == TableEvent::Reload {
            self.table.sync_url(ctx);
        }
        Ok(())
    }

    fn render(&self, ctx: RenderCtx<'_>) -> impl kxed_livecell::RenderSsr {
        ctx.render(users_table(&self.table))
    }
}

fn runtime() -> LivecellRuntime {
    let runtime = LivecellRuntime::default();
    runtime.set_recovery_enabled(true);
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

#[tokio::test]
async fn mounting_a_paged_url_renders_that_page() {
    let runtime = runtime();
    let viewer = Viewer::anonymous();
    let mounted = runtime
        .mount("/users", Some("users_page=2"), viewer)
        .await
        .unwrap();
    let html = mounted.html.as_str();

    assert_eq!(rendered_rows(html), ["row 4", "row 5", "row 6"]);
    assert!(html.contains("<caption><!--kx:t-->Users<!--/kx:t--></caption>"));
    let page_link = html
        .split_once(
            "aria-current=\"page\" aria-label=\"Page 2\" data-livecell-navigate=\"\" href=\"/users?users_page=2\"",
        )
        .and_then(|(_, rest)| rest.split_once('>'))
        .map(|(_, inner)| inner)
        .expect("current page link");
    assert!(
        page_link.starts_with("<!--kx:t-->2<!--/kx:t--></a>"),
        "{html}"
    );
    assert!(
        html.contains("href=\"/users?users_sort=name&amp;users_dir=asc\"")
            && html.contains("><!--kx:t-->Name<!--/kx:t-->"),
        "{html}"
    );
}

#[tokio::test]
async fn navigating_to_a_sorted_url_reloads_the_records_behind_it() {
    let runtime = runtime();
    let mut page = runtime.test("/users", Viewer::anonymous()).await.unwrap();
    assert_eq!(rendered_rows(page.html()), ["row 1", "row 2", "row 3"]);

    let url = "/users?users_sort=id&users_dir=desc";
    let moved = page.navigate(url).await.unwrap().page.clone();
    let response = page.response().unwrap();
    assert_eq!(navigated_url(response), url);
    let html = morph_html(response);
    assert_eq!(rendered_rows(html), ["row 9", "row 8", "row 7"]);
    // 排序落在 id 上，Name 列头仍是未排序态，链接把 id 换成自己。
    assert!(html.contains("aria-sort=\"none\""));
    assert!(
        html.contains("href=\"/users?users_sort=name&amp;users_dir=asc\"")
            && html.contains("><!--kx:t-->Name<!--/kx:t-->"),
        "{html}"
    );
    // 驱动跟着换到新的 page token：下一条命令落在导航后的页面上。
    let after = page.call("ping", []).await.unwrap();
    assert_eq!(after.page, moved);
}

#[tokio::test]
async fn a_sort_event_navigates_and_the_new_url_carries_the_query() {
    let runtime = runtime();
    let mut page = runtime.test("/users", Viewer::anonymous()).await.unwrap();

    let response = page
        .set("field:$table.users.sort", "id")
        .sync()
        .await
        .unwrap();

    assert_eq!(
        navigated_url(response),
        "/users?users_sort=id&users_dir=asc"
    );
    assert_eq!(
        rendered_rows(morph_html(response)),
        ["row 1", "row 2", "row 3"]
    );
}

#[tokio::test]
async fn remounting_a_full_url_on_a_fresh_incarnation_returns_the_same_page() {
    let owner = runtime();
    let url = "/users?users_page=3&users_sort=name&users_dir=desc&users_search=row";
    let mut page = owner.test(url, Viewer::anonymous()).await.unwrap();
    let before = rendered_rows(page.html());
    assert_eq!(before, ["row 3", "row 2", "row 1"]);

    // owner 消失：换一个 runtime incarnation 重挂，只带浏览器持有的完整 URL 与轮换前的 page token。
    let survivor = runtime();
    let remounted = page.remount_on(&survivor, url).await.unwrap();

    assert_eq!(rendered_rows(remounted.html()), before);
    remounted.assert_see("value=\"row\"");
}

/// URL 与 wire 上未声明为可排序、可筛选的字段名一律丢弃，既不进入查询也不回显到列头链接，不会触发导航。
#[tokio::test]
async fn undeclared_query_keys_from_the_url_and_the_wire_are_dropped() {
    let runtime = runtime();
    let probe = "users_sort=status&users_dir=desc&users_f_status=closed&users_s_team.name=team%209";
    let mut page = runtime
        .test(&format!("/users?{probe}"), Viewer::anonymous())
        .await
        .unwrap();
    let html = page.html();
    assert_eq!(rendered_rows(html), ["row 1", "row 2", "row 3"]);
    assert!(!html.contains("users_f_status"));
    assert!(!html.contains("users_s_team.name"));
    assert!(!html.contains("users_sort=status"));

    let response = page
        .set("field:$table.users.sort", "status")
        .sync()
        .await
        .unwrap();
    assert!(
        !response
            .effects
            .iter()
            .any(|effect| matches!(effect, Effect::Navigate { .. }))
    );
}

/// 全选把当前页记录的 key 列表写入 store 与快照，换进程重挂后 `TableState` 按 key 恢复选中态。
#[tokio::test]
async fn a_page_selection_survives_a_remount_on_a_fresh_incarnation() {
    let owner = runtime();
    let mut page = owner.test("/users", Viewer::anonymous()).await.unwrap();
    let selected = page
        .set("field:$table.users.selected", json!({"$page": true}))
        .sync()
        .await
        .unwrap();
    assert_eq!(selected.error, None);
    let html = morph_html(selected);
    let marker = "data-livecell-store data-livecell-key=\"lc-store\">";
    let start = html.find(marker).expect("store snapshot") + marker.len();
    let end = start + html[start..].find("</script>").expect("snapshot end");
    let store: Value = serde_json::from_str(&html[start..end]).expect("snapshot is JSON");
    assert_eq!(store["$table"]["users"]["selected"], json!(["1", "2", "3"]));

    let survivor = runtime();
    let remounted = page
        .set("field:$table", store["$table"].clone())
        .remount_on(&survivor, "/users")
        .await
        .unwrap();
    let html = remounted.html();
    let selected_checked = html
        .split("<input ")
        .skip(1)
        .filter_map(|part| part.split('>').next())
        .filter(|tag| {
            tag.contains("data-livecell-model=\"field:$table.users.selected\"")
                && tag.contains(" checked")
        })
        .count();
    assert_eq!(selected_checked, 3, "{html}");
    assert!(html.contains("aria-checked=\"true\""), "{html}");
}

struct AuditItemsPage {
    table: TableState,
}

impl Default for AuditItemsPage {
    fn default() -> Self {
        let rows: Vec<Value> = (1..=4)
            .map(|id| {
                json!({
                    "id": id,
                    "name": format!("row {id}"),
                    "created_at": format!("2026-01-0{id}T10:00:00Z"),
                })
            })
            .collect();
        let table = TableState::new("audit", Arc::new(MemoryRecords::new(rows)))
            .with_defaults(TableQuery::new().with_per_page(PER_PAGE))
            .default_sort_desc("created_at");
        let capabilities = audit_table(&table).capabilities();
        Self {
            table: table.declare(capabilities),
        }
    }
}

fn audit_table(state: &TableState) -> Table {
    Table::make(state)
        .column(TextColumn::make("name").sortable())
        .column(TextColumn::make("created_at").label("Created").sortable())
}

impl LiveComponent for AuditItemsPage {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        self.table.read_location(ctx.path(), ctx.query());
        self.table.load().await;
        Ok(())
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        if self.table.handle(&event, ctx).await == TableEvent::Reload {
            self.table.sync_url(ctx);
        }
        Ok(())
    }

    fn render(&self, ctx: RenderCtx<'_>) -> impl kxed_livecell::RenderSsr {
        ctx.render(audit_table(&self.table))
    }
}

#[tokio::test]
async fn default_created_at_desc_flips_on_first_click_and_supports_multi_sort() {
    let runtime = LivecellRuntime::default();
    runtime.page("/audit", AuditItemsPage::default).unwrap();
    let mut page = runtime.test("/audit", Viewer::anonymous()).await.unwrap();

    // 首屏默认按 created_at 倒序渲染，且列头 href 直接指向升序翻转而不是空排序。
    assert_eq!(rendered_rows(page.html()), ["row 4", "row 3", "row 2"]);
    assert!(page.html().contains("aria-sort=\"descending\""));
    assert!(
        page.html()
            .contains("href=\"/audit?audit_sort=created_at&amp;audit_dir=asc\"")
    );

    let flipped = page
        .set("field:$table.audit.sort", "created_at")
        .sync()
        .await
        .unwrap();
    assert_eq!(
        navigated_url(flipped),
        "/audit?audit_sort=created_at&audit_dir=asc"
    );
    assert_eq!(
        rendered_rows(morph_html(flipped)),
        ["row 1", "row 2", "row 3"]
    );

    // 再次点击回到默认倒序，URL 恢复干净无参数。
    let restored = page
        .set("field:$table.audit.sort", "created_at")
        .sync()
        .await
        .unwrap();
    assert_eq!(navigated_url(restored), "/audit");
    assert_eq!(
        rendered_rows(morph_html(restored)),
        ["row 4", "row 3", "row 2"]
    );
}
