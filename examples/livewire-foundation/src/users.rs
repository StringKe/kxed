//! 用户列表页：内存数据源、从 URL 恢复的查询、事件应用后导航，以及排序、分页、
//! 筛选与批量归档。页码、排序与筛选都在 URL 里，换进程重挂后仍停在同一页。

use kxed::plugins::livewire::elements::{HtmlA, HtmlH1, HtmlSection, ToHtml};
use kxed::plugins::livewire::sdui::{
    Button, ClosureCtx, ComponentEvent, ComponentFuture, ComponentOperation, EventContext, Html,
    IconColumn, LiveComponent, MemoryRecords, MountContext, RecordSource, RenderContext,
    SchemaRender, Select, SelectOption, Table, TableEvent, TableQuery, TableState, TextColumn,
};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

const PER_PAGE: u32 = 5;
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
        let rows = (1..=23)
            .map(|id: u64| {
                let (role, _) = ROLES[(id % 3) as usize];
                json!({
                    "id": id,
                    "name": format!("User {id:02}"),
                    "email": format!("user{id:02}@example.com"),
                    "role": role,
                    "active": !id.is_multiple_of(4),
                    "team": {"name": format!("Team {}", (id % 4) + 1)},
                })
            })
            .collect();
        Self(Arc::new(Mutex::new(rows)))
    }

    /// 页面工厂。`prewarm_assets` 会额外调用它一次且不 mount，这里只克隆共享句柄。
    pub fn page(&self) -> UsersPage {
        UsersPage::new(self.clone())
    }

    /// 每次取数都从共享集合复制一份当前快照，归档之后的查询立刻反映新数据。
    fn source(&self) -> Arc<dyn RecordSource> {
        let rows = self.0.clone();
        kxed::plugins::livewire::sdui::record_loader(move |query: TableQuery| {
            let snapshot = rows.lock().expect("users rows").clone();
            async move {
                MemoryRecords::new(snapshot)
                    .searchable(["name", "email"])
                    .load(&query)
                    .await
            }
        })
    }

    fn archive(&self, keys: &[String]) -> usize {
        let mut rows = self.0.lock().expect("users rows");
        let before = rows.len();
        rows.retain(|row| key_text(&row["id"]).is_none_or(|id| !keys.contains(&id)));
        before - rows.len()
    }
}

pub struct UsersPage {
    users: Users,
    table: TableState,
}

impl UsersPage {
    fn new(users: Users) -> Self {
        let table = TableState::new("users", users.source())
            .with_defaults(TableQuery::new().with_per_page(PER_PAGE));
        Self { users, table }
    }

    fn table(&self) -> Table {
        Table::make(&self.table)
            .caption("Users")
            .column(TextColumn::make("name").sortable())
            .column(TextColumn::make("email").sortable())
            .column(TextColumn::make("team.name").label("Team").sortable())
            .column(TextColumn::make("role").badge().sortable())
            .column(
                IconColumn::make("active")
                    .label("Active")
                    .boolean(Html::text("yes"), Html::text("no"))
                    .align_center(),
            )
            .searchable()
            .search_placeholder("Search name or email")
            .toolbar([Select::make(self.table.filter_path("role"))
                .label("Role")
                .options(
                    ROLES
                        .iter()
                        .map(|(value, label)| SelectOption::new(*value, *label)),
                )
                .live()])
            .selectable()
            .bulk_actions([Button::make("Archive selected")
                .action("archive")
                .arguments_with(|ctx: &ClosureCtx| {
                    vec![ctx.get("selected").cloned().unwrap_or(Value::Null)]
                })])
            .row_actions([Button::make("Archive").action("archive").arguments_with(
                |ctx: &ClosureCtx| vec![ctx.get("id").cloned().unwrap_or(Value::Null)],
            )])
    }
}

impl LiveComponent for UsersPage {
    fn mount<'a>(&'a mut self, context: &'a mut MountContext<'_>) -> ComponentFuture<'a> {
        let path = context.path().to_string();
        let query = context.query().map(str::to_string);
        self.table.from_location(&path, query.as_deref());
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
            match self.table.handle_event(&event).await {
                // 查询变了就把它写回地址：浏览器回退、粘贴链接与换进程重挂都能重建这一页。
                TableEvent::Reload => {
                    self.table.sync_url(context);
                    return Ok(());
                }
                TableEvent::Unchanged => return Ok(()),
                TableEvent::Ignored => {}
            }
            let ComponentOperation::Call { params, .. } = &event.operation else {
                return Ok(());
            };
            if event.target != "archive" {
                return Err(format!("unknown event {}", event.target));
            }
            let archived = self.users.archive(&keys(params));
            self.table.load().await;
            context.notify("success", format!("Archived {archived} users"));
            Ok(())
        })
    }

    fn render(&self, context: RenderContext<'_>) -> Html {
        HtmlSection::new()
            .child(HtmlH1::new().child(Html::text("Users")).to_html())
            .child(context.render(self.table()))
            .child(
                HtmlA::new()
                    .href("/a")
                    .data("livewire-navigate", "")
                    .child(Html::text("Page A")),
            )
            .to_html()
    }
}

/// 行动作传一个主键，批量动作传一个主键数组，两者都归一成 key 列表。
fn keys(params: &[Value]) -> Vec<String> {
    params
        .iter()
        .flat_map(|param| match param {
            Value::Array(items) => items.iter().filter_map(key_text).collect::<Vec<_>>(),
            other => key_text(other).into_iter().collect(),
        })
        .collect()
}

fn key_text(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => (!text.is_empty()).then(|| text.clone()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}
