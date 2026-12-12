//! 发布计划页：树形任务表（展开子任务、父子联动勾选与半选）与可拖拽重排的发布清单。
//! 清单顺序存在进程内共享集合里，重排在服务端应用后重新取数，`#plan-state` 写出服务端看到的顺序与选中集合。

use kxed::plugins::livecell::sdui::{
    record_loader, table::tree_records, ComponentEvent, EventCtx, Lazy, LiveComponent, LiveError,
    LiveResult, MemoryRecords, MountCtx, RecordError, RecordPage, RecordSource, RenderCtx,
    RenderSink, RenderSsr as _, SchemaRender, Table, TableEvent, TableQuery, TableState,
    TextColumn,
};
use kxed::serde_json::{json, Value};
use kxed::view::view;
use std::sync::{Arc, Mutex};

const TASKS: [(&str, &str, &str, &str); 7] = [
    ("api", "", "Ship the public API", "Ada"),
    ("api-docs", "api", "Write reference docs", "Grace"),
    ("api-tests", "api", "Add contract tests", "Linus"),
    ("ui", "", "Polish the admin panel", "Barbara"),
    ("ui-tables", "ui", "Tree tables", "Ada"),
    ("ui-forms", "ui", "Form validation", "Grace"),
    ("ops", "", "Prepare the rollout", "Ken"),
];

const CHECKLIST: [(&str, &str); 4] = [
    ("freeze", "Freeze the branch"),
    ("changelog", "Write the changelog"),
    ("tag", "Tag the release"),
    ("announce", "Announce the release"),
];

/// 发布清单的当前顺序。重排把整份顺序写回这里，翻页与重挂都按新顺序取数。
#[derive(Clone)]
pub struct Checklist(Arc<Mutex<Vec<Value>>>);

impl Checklist {
    pub fn seed() -> Self {
        let rows = CHECKLIST
            .iter()
            .map(|(id, title)| json!({"id": id, "title": title}))
            .collect();
        Self(Arc::new(Mutex::new(rows)))
    }

    pub fn page(&self) -> PlanPage {
        let rows = self.0.clone();
        let checklist = TableState::new(
            "checklist",
            record_loader(move |query: TableQuery| {
                let snapshot = rows.lock().expect("checklist rows").clone();
                async move { MemoryRecords::new(snapshot).load(&query).await }
            }),
        );
        PlanPage {
            store: self.clone(),
            tasks: TableState::new("tasks", record_loader(load_tasks)),
            checklist,
            reorders: Vec::new(),
            selected: Vec::new(),
        }
    }

    /// 按 key 的完整顺序重排；顺序里缺少的行保持原有相对位置追加在末尾。
    fn reorder(&self, keys: &[String]) {
        let mut rows = self.0.lock().expect("checklist rows");
        let mut ordered: Vec<Value> = keys
            .iter()
            .filter_map(|key| rows.iter().find(|row| row["id"] == json!(key)).cloned())
            .collect();
        ordered.extend(
            rows.iter()
                .filter(|row| !keys.iter().any(|key| row["id"] == json!(key)))
                .cloned(),
        );
        *rows = ordered;
    }

    fn order(&self) -> Vec<Value> {
        let rows = self.0.lock().expect("checklist rows");
        rows.iter().map(|row| row["id"].clone()).collect()
    }
}

/// 计划很小，一次取回整棵树；`tree_records` 按 `parent` 把平铺行嵌成父子结构。
async fn load_tasks(_query: TableQuery) -> Result<RecordPage, RecordError> {
    let rows = TASKS.iter().map(|(id, parent, title, owner)| {
        json!({"id": id, "parent": parent, "title": title, "owner": owner})
    });
    let records = tree_records(rows, "id", "parent");
    let total = records.len() as u64;
    Ok(RecordPage::new(records).with_total(total))
}

pub struct PlanPage {
    store: Checklist,
    tasks: TableState,
    checklist: TableState,
    reorders: Vec<Value>,
    selected: Vec<String>,
}

fn tasks_table(state: &TableState) -> Table {
    Table::make(state)
        .caption("Release plan")
        .column(TextColumn::make("title").label("Task"))
        .column(TextColumn::make("owner"))
        .selectable()
}

fn checklist_table(state: &TableState) -> Table {
    Table::make(state)
        .caption("Release checklist")
        .column(TextColumn::make("title").label("Step"))
        .reorderable()
}

impl LiveComponent for PlanPage {
    fn title(&self) -> Option<String> {
        Some("Release plan".into())
    }

    async fn mount(&mut self, _ctx: &mut MountCtx<'_>) -> LiveResult {
        self.tasks.load().await;
        self.checklist.load().await;
        Ok(())
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        if let Some(reorder) = self.checklist.reorder(&event) {
            self.store.reorder(reorder.keys());
            self.reorders
                .push(json!({"from": reorder.from(), "to": reorder.to(), "key": reorder.key()}));
            self.checklist.load().await;
            return Ok(());
        }
        if !matches!(self.tasks.handle(&event, ctx).await, TableEvent::Ignored) {
            self.selected = self.tasks.selection(ctx.field_store());
            return Ok(());
        }
        if !matches!(
            self.checklist.handle(&event, ctx).await,
            TableEvent::Ignored
        ) {
            return Ok(());
        }
        Err(LiveError::not_found(format!(
            "unknown event {}",
            event.target
        )))
    }

    fn render(&self, ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        let state = json!({
            "order": self.store.order(),
            "reorders": self.reorders,
            "selected": self.selected,
        });
        view! {
            <section>
                <h1>"Release plan"</h1>
                {Lazy::new(|sink: &mut RenderSink<'_>| ctx.render(tasks_table(&self.tasks), sink))}
                {Lazy::new(|sink: &mut RenderSink<'_>| ctx.render(checklist_table(&self.checklist), sink))}
                {Lazy::new(|sink: &mut RenderSink<'_>| super::state_dump("plan-state", &state, sink))}
            </section>
        }
        .render_to(sink);
    }
}
