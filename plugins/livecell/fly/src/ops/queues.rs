//! 队列页：每个队列一行，写出暂停状态与积压细分，行内暂停与恢复。不做吞吐图表与实时刷新，读数在进入页面与每次操作后重取。

use super::gate::{OperatorGate, Read};
use super::{log_write, QueueAdmin, QueueStatus};
use crate::account::{Operators, OperatorsError};
use crate::i18n::{builtin, msg, text};
use crate::{
    ActionScope, ActionTarget, ResourceAccess, ResourceAction, ResourceContract, ResourceError,
    ResourceErrorKind, ResourceOperation,
};
use kxed_livecell_sdui::widgets::iso_utc;
use kxed_livecell_sdui::{
    cell_text, BadgeColumn, ClosureCtx, Color, DateColumn, NumberColumn, PageLanguage, Record,
    RecordPage, Schema, Table, TableQuery, TableState, Text, TextColumn, Viewer,
};
use serde_json::{json, Value};
use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const PAUSE: &str = "pause";
const RESUME: &str = "resume";

/// 一次 mount 里按行判定动作复用刚列出的队列，不再逐行做一次积压统计。
const REUSE: Duration = Duration::from_secs(1);

type Snapshot = Arc<Mutex<Option<(Instant, Vec<QueueStatus>)>>>;

/// 队列名就是记录 id。只对 `operators` 登记的运维开放，其他人在导航里看不到这一页，直接打开得到无权页。
pub struct QueuesResource {
    admin: Arc<dyn QueueAdmin>,
    gate: OperatorGate,
    snapshot: Snapshot,
}

impl Clone for QueuesResource {
    fn clone(&self) -> Self {
        Self {
            admin: self.admin.clone(),
            gate: self.gate.clone(),
            snapshot: self.snapshot.clone(),
        }
    }
}

impl QueuesResource {
    /// `role_of` 给出 viewer 在当前租户里的角色，接 `FlyAccounts` 时写 `accounts.member_role_of(&viewer).await.map_err(into_resource_error)`。
    /// `operators` 的 `roles` 为空或名字不合规则时返回 [`OperatorsError`]。
    pub fn new<F, Fut>(
        admin: Arc<dyn QueueAdmin>,
        operators: Operators,
        role_of: F,
    ) -> Result<Self, OperatorsError>
    where
        F: Fn(Viewer) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<Option<String>, ResourceError>> + Send + 'static,
    {
        Ok(Self {
            admin,
            gate: OperatorGate::new(operators, role_of)?,
            snapshot: Snapshot::default(),
        })
    }

    async fn queues(&self, read: Read) -> Result<Vec<QueueStatus>, ResourceError> {
        if read == Read::Recent {
            let snapshot = self.snapshot.lock().ok();
            let fresh = snapshot.as_ref().and_then(|slot| slot.as_ref());
            if let Some((_, queues)) = fresh.filter(|(at, _)| at.elapsed() < REUSE) {
                return Ok(queues.clone());
            }
        }
        let queues = self.admin.queues().await?;
        if let Ok(mut snapshot) = self.snapshot.lock() {
            *snapshot = Some((Instant::now(), queues.clone()));
        }
        Ok(queues)
    }

    async fn status(&self, name: &str, read: Read) -> Result<QueueStatus, ResourceError> {
        let queues = self.queues(read).await?;
        let found = queues.into_iter().find(|queue| queue.name == name);
        found.ok_or_else(|| ResourceError::operation(ResourceErrorKind::NotFound))
    }

    fn forget(&self) {
        if let Ok(mut snapshot) = self.snapshot.lock() {
            *snapshot = None;
        }
    }
}

impl ResourceContract for QueuesResource {
    type Record = Value;
    type Id = String;

    fn label() -> String {
        "Queue".to_owned()
    }

    fn plural_label() -> String {
        "Queues".to_owned()
    }

    fn localized_label(page: &impl PageLanguage) -> String {
        text(page, "fly-queues-label", &[])
    }

    fn localized_plural_label(page: &impl PageLanguage) -> String {
        text(page, "fly-queues-plural-label", &[])
    }

    fn empty_heading(page: &impl PageLanguage) -> Option<String> {
        Some(text(page, "fly-queues-empty", &[]))
    }

    fn empty_description(page: &impl PageLanguage) -> Option<String> {
        Some(text(page, "fly-queues-empty-description", &[]))
    }

    fn record_label(record: &Value, _page: &impl PageLanguage) -> String {
        cell_text(record.get("name"))
    }

    fn table(state: &TableState) -> Table {
        let count = |name: &str, label: &'static str| NumberColumn::make(name).label(msg(label));
        let status = BadgeColumn::make("paused")
            .label(msg("fly-queues-status"))
            .format_state_using(status_text)
            .color_for("true", Color::Warning)
            .color_for("false", Color::Success);
        let until = DateColumn::make("paused_until")
            .label(msg("fly-queues-paused-until"))
            .viewer_time_zone()
            .placeholder(until_placeholder);
        Table::make(state)
            .column(TextColumn::make("name").label(msg("fly-queues-name")))
            .column(status)
            .column(until)
            .column(count("scheduled", "fly-queues-scheduled"))
            .column(count("queued", "fly-queues-queued"))
            .column(count("running", "fly-queues-running"))
            .column(count("waiting", "fly-queues-waiting"))
            .column(count("unfinished", "fly-queues-unfinished"))
    }

    fn table_defaults() -> TableQuery {
        TableQuery::new().cursor_pagination()
    }

    fn form() -> Schema {
        Schema::new()
    }

    fn record_value(record: &Value) -> Value {
        record.clone()
    }

    /// 只放行列表；队列没有详情页，也不能新建或删除。
    async fn access(
        &self,
        viewer: &Viewer,
        id: Option<&String>,
    ) -> Result<ResourceAccess, ResourceError> {
        if id.is_some() || !self.gate.allows(viewer, Read::Recent).await? {
            return Ok(ResourceAccess::none());
        }
        Ok(ResourceAccess::none().allow(ResourceOperation::List))
    }

    /// 队列只有十几个，一页列完，不分页。
    async fn list(
        &self,
        viewer: &Viewer,
        _query: &TableQuery,
    ) -> Result<RecordPage, ResourceError> {
        self.gate.require(viewer, Read::Recent).await?;
        let queues = self.queues(Read::Fresh).await?;
        let records = queues
            .iter()
            .map(|queue| Record::new(queue.name.clone(), value(queue)));
        Ok(RecordPage::new(records).with_cursors(None, None))
    }

    async fn find(&self, viewer: &Viewer, id: &String) -> Result<Value, ResourceError> {
        self.gate.require(viewer, Read::Recent).await?;
        Ok(value(&self.status(id, Read::Recent).await?))
    }

    fn actions() -> Vec<ResourceAction> {
        let pause = ResourceAction::new(PAUSE, ActionScope::Record).configure(|action| {
            action
                .label(msg("fly-queues-pause"))
                .color(Color::Warning)
                .requires_confirmation()
                .modal_heading(msg("fly-queues-pause-heading"))
                .modal_description(msg("fly-queues-pause-description"))
                .modal_submit_label(msg("fly-queues-pause"))
        });
        let resume = ResourceAction::new(RESUME, ActionScope::Record)
            .configure(|action| action.label(msg("fly-queues-resume")));
        vec![
            pause.success_notification(Text::msg("fly-queues-pause-done")),
            resume.success_notification(Text::msg("fly-queues-resume-done")),
        ]
    }

    /// 暂停只给运行中的队列，恢复只给暂停的队列。
    async fn authorize_action(
        &self,
        viewer: &Viewer,
        action: &str,
        id: Option<&String>,
    ) -> Result<bool, ResourceError> {
        let Some(name) = id else {
            return Ok(false);
        };
        if !self.gate.allows(viewer, Read::Recent).await? {
            return Ok(false);
        }
        let paused = self.status(name, Read::Recent).await?.paused;
        Ok(match action {
            PAUSE => !paused,
            RESUME => paused,
            _ => false,
        })
    }

    /// 写入前重读调用者的角色；暂停与恢复都可以重复执行，不再核对队列此刻的状态。
    async fn run_action(
        &self,
        viewer: &Viewer,
        action: &str,
        target: &ActionTarget<String>,
        _data: &Value,
    ) -> Result<(), ResourceError> {
        self.gate.require(viewer, Read::Fresh).await?;
        let ActionTarget::Record(name) = target else {
            return Err(ResourceError::operation(ResourceErrorKind::Denied));
        };
        let applied = match action {
            PAUSE => self.admin.pause(name).await.map(|()| "queue.pause"),
            RESUME => self.admin.resume(name).await.map(|()| "queue.resume"),
            _ => Err(ResourceError::operation(ResourceErrorKind::Denied)),
        };
        self.forget();
        log_write(viewer, applied?, &[name.as_str()]);
        Ok(())
    }
}

fn value(queue: &QueueStatus) -> Value {
    json!({
        "id": queue.name,
        "name": queue.name,
        "paused": queue.paused,
        "paused_until": queue.paused_until.map(iso_utc),
        "scheduled": queue.scheduled,
        "queued": queue.queued,
        "running": queue.running,
        "waiting": queue.waiting,
        "unfinished": queue.unfinished(),
    })
}

fn status_text(ctx: &ClosureCtx<'_>) -> String {
    let key = match ctx.get("paused") {
        Some(Value::Bool(true)) => "fly-queues-paused",
        _ => "fly-queues-active",
    };
    builtin().text(ctx, key)
}

/// 暂停而没有期限的队列写明要手动恢复，运行中的队列这一格留空。
fn until_placeholder(ctx: &ClosureCtx<'_>) -> String {
    match ctx.get("paused") {
        Some(Value::Bool(true)) => builtin().text(ctx, "fly-queues-until-resumed"),
        _ => String::new(),
    }
}
