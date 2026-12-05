//! Fly 后台 Cron 计划运维资源：`CronAdmin` 抽象与 `CronSchedulesResource`。
//! `kxed-plugins` 不依赖 `kxed-runtime`，数据面经 [`CronAdmin`] 由 `kxed` facade 的 `FlyQueueAdminPlugin` 注入 `AppState`。

use kxed_livecell::fly::account::{Operators, OperatorsError};
use kxed_livecell::fly::sdui::{
    cell_text, BadgeColumn, Color, DateColumn, Infolist, PageLanguage, Record, RecordPage, Schema,
    Table, TableQuery, TableState, TextColumn, TextEntry, Viewer,
};
use kxed_livecell::fly::{
    ActionScope, ActionTarget, ResourceAccess, ResourceAction, ResourceContract, ResourceError,
    ResourceErrorKind, ResourceOperation, ResourceRoutes,
};
use serde_json::{json, Value};
use std::future::Future;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

const ACTION_TRIGGER: &str = "trigger";

/// 单条 Cron 计划视图。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CronScheduleView {
    pub id: String,
    pub name: String,
    pub task: String,
    pub expression: String,
    pub misfire: String,
    pub overlap: String,
    pub declared: bool,
    pub next_fire_at: Option<SystemTime>,
}

/// 一页 Cron 计划与游标。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CronSchedulePageView {
    pub rows: Vec<CronScheduleView>,
    pub next: Option<String>,
}

/// Cron 计划运维数据面，由宿主（如 `kxed` facade）用 `TaskService` 实现并注入 `AppState`（`Arc<dyn CronAdmin>`）。
pub trait CronAdmin: Send + Sync + 'static {
    fn schedules<'a>(
        &'a self,
        task: Option<&'a str>,
        after: Option<&'a str>,
        limit: usize,
    ) -> kxed_livecell::ComponentFuture<'a, Result<CronSchedulePageView, ResourceError>>;

    fn trigger<'a>(
        &'a self,
        id: &'a str,
    ) -> kxed_livecell::ComponentFuture<'a, Result<String, ResourceError>>;
}

type RoleOf = Arc<
    dyn Fn(Viewer) -> kxed_livecell::ComponentFuture<'static, Result<Option<String>, ResourceError>>
        + Send
        + Sync,
>;

#[derive(Clone)]
struct OperatorCheck {
    operators: Operators,
    role_of: RoleOf,
}

impl OperatorCheck {
    fn new<F, Fut>(operators: Operators, role_of: F) -> Result<Self, OperatorsError>
    where
        F: Fn(Viewer) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<Option<String>, ResourceError>> + Send + 'static,
    {
        operators.check(&[])?;
        Ok(Self {
            operators,
            role_of: Arc::new(move |viewer| Box::pin(role_of(viewer))),
        })
    }

    async fn is_operator(&self, viewer: &Viewer) -> Result<bool, ResourceError> {
        if viewer.tenant() != Some(self.operators.tenant.as_str()) || viewer.subject().is_none() {
            return Ok(false);
        }
        let role = (self.role_of)(viewer.clone()).await?;
        Ok(role.is_some_and(|role| self.operators.roles.contains(&role)))
    }
}

/// Fly 后台 Cron 定时计划运维资源：展示全部计划、状态与下次触发时间，支持运维行内「立即触发」。
#[derive(Clone)]
pub struct CronSchedulesResource {
    admin: Arc<dyn CronAdmin>,
    gate: OperatorCheck,
}

impl CronSchedulesResource {
    /// 构造 Cron 运维资源；`admin` 从 `ctx.state::<Arc<dyn CronAdmin>>()` 取得，仅对 `operators` 开放。
    pub fn new<F, Fut>(
        admin: Arc<dyn CronAdmin>,
        operators: Operators,
        role_of: F,
    ) -> Result<Self, OperatorsError>
    where
        F: Fn(Viewer) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<Option<String>, ResourceError>> + Send + 'static,
    {
        Ok(Self {
            admin,
            gate: OperatorCheck::new(operators, role_of)?,
        })
    }
}

fn format_time(time: Option<SystemTime>) -> Value {
    match time.and_then(|t| t.duration_since(UNIX_EPOCH).ok()) {
        Some(duration) => Value::from(duration.as_secs()),
        None => Value::Null,
    }
}

fn row_to_value(row: &CronScheduleView) -> Value {
    json!({
        "id": row.id,
        "name": row.name,
        "task": row.task,
        "expression": row.expression,
        "misfire": row.misfire,
        "overlap": row.overlap,
        "declared": row.declared,
        "next_fire_at": format_time(row.next_fire_at),
    })
}

impl ResourceContract for CronSchedulesResource {
    type Record = Value;
    type Id = String;

    fn routes() -> ResourceRoutes {
        ResourceRoutes::new("cron-schedules")
    }

    fn label() -> String {
        "Cron Schedule".to_owned()
    }

    fn plural_label() -> String {
        "Cron Schedules".to_owned()
    }

    fn record_label(record: &Value, _page: &impl PageLanguage) -> String {
        cell_text(record.get("name"))
    }

    fn table(state: &TableState) -> Table {
        let declared = BadgeColumn::make("declared")
            .label("Declared")
            .color_for("true", Color::Success)
            .color_for("false", Color::Warning);
        Table::make(state)
            .searchable()
            .column(TextColumn::make("name").label("Name").nowrap())
            .column(TextColumn::make("task").label("Task").nowrap())
            .column(TextColumn::make("expression").label("Expression").nowrap())
            .column(TextColumn::make("misfire").label("Misfire"))
            .column(TextColumn::make("overlap").label("Overlap"))
            .column(declared)
            .column(DateColumn::make("next_fire_at").label("Next Fire").viewer_time_zone())
    }

    fn form() -> Schema {
        Schema::new()
    }

    fn infolist(record: &Value) -> Infolist {
        Infolist::make(record.clone())
            .columns(1u8)
            .columns_sm(2u8)
            .entry(TextEntry::make("id").label("ID").copyable())
            .entry(TextEntry::make("name").label("Name").copyable())
            .entry(TextEntry::make("task").label("Task").copyable())
            .entry(TextEntry::make("expression").label("Expression").copyable())
            .entry(TextEntry::make("misfire").label("Misfire"))
            .entry(TextEntry::make("overlap").label("Overlap"))
            .entry(TextEntry::make("declared").label("Declared").badge())
            .entry(TextEntry::make("next_fire_at").label("Next Fire"))
    }

    fn record_value(record: &Value) -> Value {
        record.clone()
    }

    fn actions() -> Vec<ResourceAction> {
        vec![ResourceAction::new(ACTION_TRIGGER, ActionScope::Record)
            .configure(|action| action.label("Trigger Now").requires_confirmation())]
    }

    async fn access(
        &self,
        viewer: &Viewer,
        _id: Option<&String>,
    ) -> Result<ResourceAccess, ResourceError> {
        if self.gate.is_operator(viewer).await? {
            Ok(ResourceAccess::none()
                .allow(ResourceOperation::List)
                .allow(ResourceOperation::View))
        } else {
            Ok(ResourceAccess::none())
        }
    }

    async fn authorize_action(
        &self,
        viewer: &Viewer,
        action: &str,
        _id: Option<&String>,
    ) -> Result<bool, ResourceError> {
        if action != ACTION_TRIGGER {
            return Ok(false);
        }
        self.gate.is_operator(viewer).await
    }

    async fn run_action(
        &self,
        viewer: &Viewer,
        action: &str,
        target: &ActionTarget<String>,
        _data: &Value,
    ) -> Result<(), ResourceError> {
        if action != ACTION_TRIGGER {
            return Err(ResourceError::operation(ResourceErrorKind::NotFound));
        }
        if !self.gate.is_operator(viewer).await? {
            return Err(ResourceError::operation(ResourceErrorKind::Denied));
        }
        let ActionTarget::Record(id) = target else {
            return Err(ResourceError::operation(ResourceErrorKind::Invalid));
        };
        let _ = self.admin.trigger(id).await?;
        Ok(())
    }

    async fn list(&self, viewer: &Viewer, query: &TableQuery) -> Result<RecordPage, ResourceError> {
        if !self.gate.is_operator(viewer).await? {
            return Err(ResourceError::operation(ResourceErrorKind::Denied));
        }
        let task = query
            .filters()
            .get("task")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let limit = usize::try_from(query.per_page().clamp(1, 256)).unwrap_or(50);
        let page = self
            .admin
            .schedules(task, query.cursor(), limit)
            .await?;
        let search = query.search().trim().to_ascii_lowercase();
        let records = page
            .rows
            .iter()
            .filter(|row| {
                search.is_empty()
                    || row.name.to_ascii_lowercase().contains(&search)
                    || row.task.to_ascii_lowercase().contains(&search)
                    || row.expression.to_ascii_lowercase().contains(&search)
            })
            .map(|row| Record::new(row.id.clone(), row_to_value(row)));
        let mut record_page = RecordPage::new(records);
        if page.next.is_some() {
            record_page = record_page.with_more(true);
        }
        Ok(record_page)
    }

    async fn find(&self, viewer: &Viewer, id: &String) -> Result<Value, ResourceError> {
        if !self.gate.is_operator(viewer).await? {
            return Err(ResourceError::operation(ResourceErrorKind::Denied));
        }
        let mut after: Option<String> = None;
        loop {
            let page = self.admin.schedules(None, after.as_deref(), 256).await?;
            if let Some(found) = page.rows.iter().find(|row| &row.id == id) {
                return Ok(row_to_value(found));
            }
            match page.next {
                Some(cursor) => after = Some(cursor),
                None => return Err(ResourceError::operation(ResourceErrorKind::NotFound)),
            }
        }
    }
}
