//! 用户列表页：内存数据源，覆盖排序、分页、筛选面板、列显隐、分组、汇总行、行选择与批量归档。
//! 页码、排序、筛选、分组与可见列均同步至 URL，换进程重挂后仍停在同一视图。

use kxed::plugins::livecell::sdui::{
    Action, ActionOutcome, ActionSet, ComponentEvent, DateColumn, EventCtx, FilterOption,
    IconColumn, Lazy, LiveComponent, LiveError, LiveResult, MemoryRecords, MountCtx, PreEscaped,
    RecordSource, RenderCtx, RenderSink, RenderSsr as _, SchemaRender, SelectFilter,
    SharedRecordSource, Table, TableEvent, TableQuery, TableState, TernaryFilter, TextColumn,
};
use kxed::prelude::*;
use kxed::serde_json::{json, Value};
use kxed::view::view;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

const PER_PAGE: u32 = 5;
/// 种子行数，`/panel` 的 Users 延迟徽章推送的计数也取它。
pub(super) const SEEDED: u64 = 23;
const ROLES: &[(&str, &str)] = &[
    ("admin", "Admin"),
    ("editor", "Editor"),
    ("viewer", "Viewer"),
];

/// 进程内共享的行集合。批量归档真的把行删掉，翻页、筛选与总数因此都看得到结果。
#[derive(Clone)]
pub struct Users(Arc<Mutex<Vec<Value>>>);

impl Users {
    pub fn seed() -> Self {
        let rows = (1..=SEEDED)
            .map(|id: u64| {
                let (role, _) = ROLES[(id % 3) as usize];
                json!({
                    "id": id,
                    "name": format!("User {id:02}"),
                    "email": format!("user{id:02}@example.com"),
                    "role": role,
                    "active": !id.is_multiple_of(4),
                    "team": {"name": format!("Team {}", (id % 4) + 1)},
                    "joined_at": format!("2026-09-{id:02}T20:30:00Z"),
                })
            })
            .collect();
        Self(Arc::new(Mutex::new(rows)))
    }

    /// 页面工厂是同步的，这里只克隆共享句柄。
    pub fn page(&self) -> UsersPage {
        UsersPage::new(self.clone())
    }

    /// 每次取数都从共享集合复制一份当前快照，归档之后的查询立刻反映新数据。
    fn source(&self) -> SharedRecordSource {
        let rows = self.0.clone();
        kxed::plugins::livecell::sdui::record_loader(move |query: TableQuery| {
            let snapshot = rows.lock().expect("users rows").clone();
            async move {
                MemoryRecords::new(snapshot)
                    .searchable(["name", "email"])
                    .summarize(summarize)
                    .load(&query)
                    .await
            }
        })
    }

    fn archive(&self, ids: &[u64]) -> usize {
        let mut rows = self.0.lock().expect("users rows");
        let before = rows.len();
        rows.retain(|row| row["id"].as_u64().is_none_or(|id| !ids.contains(&id)));
        before - rows.len()
    }
}

pub struct UsersPage {
    table: TableState,
    actions: ActionSet,
}

impl UsersPage {
    /// URL 与 wire 只能驱动表格声明过的排序、搜索、筛选与分组。
    fn new(users: Users) -> Self {
        let table = TableState::new("users", users.source())
            .with_defaults(TableQuery::new().with_per_page(PER_PAGE));
        let capabilities = users_table(&table).capabilities();
        Self {
            table: table.declare(capabilities),
            actions: user_actions(),
        }
    }
}

fn users_table(state: &TableState) -> Table {
    Table::make(state)
        .caption("Users")
        .column(
            TextColumn::make("name")
                .sortable()
                .searchable()
                .summary_label("Rows")
                .summarize(),
        )
        .column(TextColumn::make("email").sortable().toggleable())
        .column(
            TextColumn::make("team.name")
                .label("Team")
                .sortable()
                .toggleable_hidden(),
        )
        .column(TextColumn::make("role").badge().sortable().summarize())
        // 加入时刻是 UTC 晚上 20:30，东八区的浏览器里日期已是第二天，换算一眼可见。
        .column(
            DateColumn::make("joined_at")
                .label("Joined")
                .date_only()
                .viewer_time_zone()
                .sortable()
                .toggleable(),
        )
        .column(
            IconColumn::make("active")
                .label("Active")
                .boolean(
                    PreEscaped("yes".to_owned()),
                    PreEscaped("no".to_owned()),
                )
                .align_center()
                .width("6rem"),
        )
        .searchable()
        .search_placeholder("Search name or email")
        .filter(
            SelectFilter::make("role")
                .label("Role")
                .options(
                    ROLES
                        .iter()
                        .map(|(value, label)| FilterOption::new(*value, *label)),
                )
                .placeholder("Any role"),
        )
        .filter(
            TernaryFilter::make("active")
                .label("Active")
                .labels("Yes", "No"),
        )
        .group("role", "Role")
        .per_page_options([5, 10, 25])
        .columns_label("Visible columns")
        .selectable()
}

/// 行动作与批量动作都调用 procedure：行 key 只取本页已渲染的记录，批量取选中与本页的交集。
fn user_actions() -> ActionSet {
    ActionSet::new()
        .row(
            Action::make("archive")
                .label("Archive")
                .ghost()
                .run(archive_user)
                .success("User archived"),
        )
        .bulk(
            Action::make("archive_selected")
                .label("Archive selected")
                .run(archive_users)
                .success("Selected users archived"),
        )
}

#[derive(Debug, Serialize, Deserialize, garde::Validate, utoipa::ToSchema)]
pub struct ArchiveUsers {
    #[garde(length(min = 1, max = 100))]
    pub ids: Vec<u64>,
}

/// 归档一位用户。
#[mutation(name = "users.archive", public)]
pub(crate) async fn archive_user(ctx: &AppCtx, input: Id<u64>) -> Result<usize, AppErr> {
    Ok(ctx.require_state::<Users>()?.archive(&[input.into_inner()]))
}

/// 归档选中的用户。
#[mutation(name = "users.archive_selected", public)]
pub(crate) async fn archive_users(ctx: &AppCtx, input: ArchiveUsers) -> Result<usize, AppErr> {
    Ok(ctx.require_state::<Users>()?.archive(&input.ids))
}

impl LiveComponent for UsersPage {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        self.table.read_location(ctx.path(), ctx.query());
        self.table.load().await;
        self.actions.collect(&self.table, ctx.procedures()?).await
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        match self.actions.handle(&event, ctx, &self.table).await? {
            ActionOutcome::Ignored => {}
            ActionOutcome::Failed => return Ok(()),
            _ => {
                self.table.load().await;
                return self.actions.collect(&self.table, ctx.procedures()?).await;
            }
        }
        match self.table.handle(&event, ctx).await {
            // 查询变了就把它写回地址：浏览器回退、粘贴链接与换进程重挂都能重建这一页。
            TableEvent::Reload => {
                self.table.sync_url(ctx);
                self.actions.collect(&self.table, ctx.procedures()?).await
            }
            TableEvent::Unchanged => Ok(()),
            TableEvent::Ignored => Err(LiveError::not_found(format!(
                "unknown event {}",
                event.target
            ))),
        }
    }

    fn render(&self, ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        let table = users_table(&self.table)
            .bulk_actions(self.actions.bulk_actions())
            .row_actions(self.actions.row_actions());
        view! {
            <section>
                <h1>"Users"</h1>
                {Lazy::new(|sink: &mut RenderSink<'_>| ctx.render_ref(&table, sink))}
                <a href="/a" data-livecell-navigate="">"Page A"</a>
            </section>
        }
        .render_to(sink);
    }
}

/// 汇总由数据源在筛选后的整个结果集上算一次，翻页不改变它。
fn summarize(rows: &[&Value]) -> BTreeMap<String, Value> {
    let admins = rows
        .iter()
        .filter(|row| row["role"] == json!("admin"))
        .count();
    BTreeMap::from([
        ("name".to_string(), json!(rows.len())),
        ("role".to_string(), json!(format!("{admins} admins"))),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn row_and_bulk_archive_remove_exactly_the_selected_rows() {
        let users = Users::seed();
        assert_eq!(users.archive(&[3]), 1);
        assert_eq!(users.archive(&[1, 2, 3]), 2);
        assert_eq!(users.archive(&[99]), 0);
        let rows = users.0.lock().unwrap();
        assert_eq!(rows.len(), 20);
        assert!(rows.iter().all(|row| row["id"].as_u64().unwrap() > 3));
    }

    #[test]
    fn summary_covers_every_filtered_row() {
        let users = Users::seed();
        let rows = users.0.lock().unwrap();
        let refs = rows.iter().collect::<Vec<_>>();
        let admins = refs.iter().filter(|row| row["role"] == "admin").count();
        assert!(admins > 0);
        let summary = summarize(&refs);
        assert_eq!(summary["name"], json!(23));
        assert_eq!(summary["role"], json!(format!("{admins} admins")));
    }
}
