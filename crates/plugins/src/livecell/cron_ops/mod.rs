//! Fly 后台 Cron 计划运维资源：`CronAdmin` 抽象与 `CronSchedulesResource`。
//! `kxed-plugins` 不依赖 `kxed-runtime`，数据面经 [`CronAdmin`] 由 `kxed` facade 的 `FlyQueueAdminPlugin` 注入 `AppState`。

mod describe;
mod presentation;
mod query;
#[cfg(test)]
mod query_tests;
#[cfg(test)]
mod tests;

use kxed_livecell::fly::sdui::{
    Infolist, PageLanguage, PreEscaped, RecordPage, Schema, Table, TableQuery, TableSort,
    TableState, Viewer, cell_text,
};
use kxed_livecell::fly::{
    ActionTarget, ResourceAccess, ResourceAction, ResourceContract, ResourceError,
    ResourceErrorKind, ResourceOperation, ResourceRoutes,
};
use presentation::{ACTION_PAUSE, ACTION_RESUME, ACTION_TRIGGER, text};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

/// 默认 Cron 运维动作 ID。
pub const DEFAULT_CRON_OPS_ACTION: &str = "Ops::Action::\"ManageCron\"";

/// 单条 Cron 计划视图。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CronScheduleView {
    pub id: String,
    pub name: String,
    pub label: Option<String>,
    pub description: Option<String>,
    pub task: String,
    pub expression: String,
    pub misfire: String,
    pub overlap: String,
    pub declared: bool,
    pub paused: bool,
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

    fn pause<'a>(
        &'a self,
        id: &'a str,
    ) -> kxed_livecell::ComponentFuture<'a, Result<(), ResourceError>>;

    fn resume<'a>(
        &'a self,
        id: &'a str,
    ) -> kxed_livecell::ComponentFuture<'a, Result<(), ResourceError>>;
}

/// Fly 后台 Cron 定时计划运维资源：展示全部计划、状态与下次触发时间，支持运维「立即执行」与「暂停 / 恢复」。
#[derive(Clone)]
pub struct CronSchedulesResource {
    admin: Arc<dyn CronAdmin>,
    action: String,
}

impl CronSchedulesResource {
    /// 创建 Cron 运维资源。[`Authorizer`](kxed_core::auth::Authorizer) 默认检查 `Ops::Action::"ManageCron"`，可用 [`Self::with_action`] 修改。
    pub fn new(admin: Arc<dyn CronAdmin>) -> Self {
        Self {
            admin,
            action: DEFAULT_CRON_OPS_ACTION.to_owned(),
        }
    }

    /// 覆盖运维准入动作 ID。
    #[must_use]
    pub fn with_action(mut self, action: impl Into<String>) -> Self {
        self.action = action.into();
        self
    }

    async fn is_operator(&self, viewer: &Viewer) -> Result<bool, ResourceError> {
        viewer
            .can_action(&self.action)
            .await
            .map_err(|_| ResourceError::operation(ResourceErrorKind::Failed))
    }

    async fn find_schedule(&self, id: &str) -> Result<Option<CronScheduleView>, ResourceError> {
        let mut after: Option<String> = None;
        let mut seen = BTreeSet::new();
        for _ in 0..64 {
            let page = self.admin.schedules(None, after.as_deref(), 256).await?;
            if let Some(found) = page.rows.into_iter().find(|row| row.id == id) {
                return Ok(Some(found));
            }
            match page.next {
                Some(cursor) if !cursor.is_empty() && seen.insert(cursor.clone()) => {
                    after = Some(cursor);
                }
                _ => return Ok(None),
            }
        }
        Ok(None)
    }
}

fn format_time(time: Option<SystemTime>) -> Value {
    match time.and_then(|t| t.duration_since(UNIX_EPOCH).ok()) {
        Some(duration) => Value::from(duration.as_secs()),
        None => Value::Null,
    }
}

pub(super) fn row_to_value(row: &CronScheduleView) -> Value {
    json!({
        "id": row.id,
        "name": row.name,
        "label": row.label,
        "description": row.description,
        "task": row.task,
        "expression": row.expression,
        "misfire": row.misfire,
        "overlap": row.overlap,
        "declared": row.declared,
        "paused": row.paused,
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

    fn localized_label(page: &impl PageLanguage) -> String {
        text(page, "fly-cron-label")
    }

    fn localized_plural_label(page: &impl PageLanguage) -> String {
        text(page, "fly-cron-plural-label")
    }

    fn icon() -> Option<PreEscaped<String>> {
        Some(kxed_livecell::sdui::icons::clock())
    }

    fn empty_heading(page: &impl PageLanguage) -> Option<String> {
        Some(text(page, "fly-cron-empty"))
    }

    fn empty_description(page: &impl PageLanguage) -> Option<String> {
        Some(text(page, "fly-cron-empty-description"))
    }

    fn record_label(record: &Value, _page: &impl PageLanguage) -> String {
        record
            .get("label")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| cell_text(record.get("name")))
    }

    fn table(state: &TableState) -> Table {
        presentation::table(state)
    }

    /// 默认按最近一次触发时间升序展示，与页码分页模式保持一致。
    fn table_defaults() -> TableQuery {
        TableQuery::new().with_sort(TableSort::ascending("next_fire_at"))
    }

    fn form() -> Schema {
        Schema::new()
    }

    fn infolist(record: &Value) -> Infolist {
        presentation::infolist(record)
    }

    fn record_value(record: &Value) -> Value {
        record.clone()
    }

    fn actions(&self) -> Vec<ResourceAction> {
        presentation::actions()
    }

    async fn access(
        &self,
        viewer: &Viewer,
        _id: Option<&String>,
    ) -> Result<ResourceAccess, ResourceError> {
        if self.is_operator(viewer).await? {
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
        id: Option<&String>,
    ) -> Result<bool, ResourceError> {
        if !matches!(action, ACTION_TRIGGER | ACTION_PAUSE | ACTION_RESUME) {
            return Ok(false);
        }
        if !self.is_operator(viewer).await? {
            return Ok(false);
        }
        if action == ACTION_TRIGGER {
            return Ok(true);
        }
        let Some(id) = id else {
            return Ok(false);
        };
        let Some(row) = self.find_schedule(id).await? else {
            return Ok(false);
        };
        Ok(match action {
            ACTION_PAUSE => !row.paused,
            ACTION_RESUME => row.paused,
            _ => false,
        })
    }

    async fn run_action(
        &self,
        viewer: &Viewer,
        action: &str,
        target: &ActionTarget<String>,
        _data: &Value,
    ) -> Result<(), ResourceError> {
        if !matches!(action, ACTION_TRIGGER | ACTION_PAUSE | ACTION_RESUME) {
            return Err(ResourceError::operation(ResourceErrorKind::NotFound));
        }
        if !self.is_operator(viewer).await? {
            return Err(ResourceError::operation(ResourceErrorKind::Denied));
        }
        let ActionTarget::Record(id) = target else {
            return Err(ResourceError::operation(ResourceErrorKind::Invalid));
        };
        match action {
            ACTION_TRIGGER => {
                let _ = self.admin.trigger(id).await?;
                Ok(())
            }
            ACTION_PAUSE => {
                let row = self
                    .find_schedule(id)
                    .await?
                    .ok_or_else(|| ResourceError::operation(ResourceErrorKind::NotFound))?;
                if row.paused {
                    return Err(ResourceError::operation(ResourceErrorKind::Conflict));
                }
                self.admin.pause(id).await
            }
            ACTION_RESUME => {
                let row = self
                    .find_schedule(id)
                    .await?
                    .ok_or_else(|| ResourceError::operation(ResourceErrorKind::NotFound))?;
                if !row.paused {
                    return Err(ResourceError::operation(ResourceErrorKind::Conflict));
                }
                self.admin.resume(id).await
            }
            _ => Err(ResourceError::operation(ResourceErrorKind::NotFound)),
        }
    }

    async fn list(&self, viewer: &Viewer, query: &TableQuery) -> Result<RecordPage, ResourceError> {
        if !self.is_operator(viewer).await? {
            return Err(ResourceError::operation(ResourceErrorKind::Denied));
        }
        query::list_schedules(self.admin.as_ref(), query).await
    }

    async fn find(&self, viewer: &Viewer, id: &String) -> Result<Value, ResourceError> {
        if !self.is_operator(viewer).await? {
            return Err(ResourceError::operation(ResourceErrorKind::Denied));
        }
        let row = self
            .find_schedule(id)
            .await?
            .ok_or_else(|| ResourceError::operation(ResourceErrorKind::NotFound))?;
        Ok(row_to_value(&row))
    }
}
