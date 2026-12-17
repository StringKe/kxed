//! 队列页：每个队列一行，写出暂停状态与积压细分，行内暂停与恢复。不做吞吐图表与实时刷新，读数在进入页面与每次操作后重取。

use super::gate::OperatorGate;
use super::{QueueAdmin, QueueStatus};
use crate::fly::i18n::{builtin, msg, text};
use crate::fly::{
    ActionScope, ActionTarget, ResourceAction, ResourceContract, ResourceError, ResourceErrorKind,
    ResourceProcedures,
};
use crate::sdui::{
    cell_text, ActionToggleColumn, ClosureCtx, Color, DateColumn, Infolist, NumberColumn,
    NumberEntry, PageLanguage, PreEscaped, Schema, Table, TableQuery, TableSort, TableState, Text,
    TextColumn, TextEntry, Viewer,
};
use serde_json::Value;
use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const ACTION_MANAGE_QUEUES: &str = "Ops::Action::ManageQueues";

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
    /// 创建队列运维资源页，默认按 `Ops::Action::ManageQueues` 经 `kxed_core::auth::Authorizer` 判定。
    pub fn new(admin: Arc<dyn QueueAdmin>) -> Self {
        Self {
            admin,
            gate: OperatorGate::new(ACTION_MANAGE_QUEUES),
            snapshot: Snapshot::default(),
        }
    }

    pub fn with_action(mut self, action: impl Into<Arc<str>>) -> Self {
        self.gate = OperatorGate::new(action);
        self
    }

    async fn queues(&self) -> Result<Vec<QueueStatus>, ResourceError> {
        if let Ok(snapshot) = self.snapshot.lock() {
            if let Some((_, queues)) = snapshot.as_ref().filter(|(at, _)| at.elapsed() < REUSE) {
                return Ok(queues.clone());
            }
        }
        let queues = self.admin.queues().await?;
        if let Ok(mut snapshot) = self.snapshot.lock() {
            *snapshot = Some((Instant::now(), queues.clone()));
        }
        Ok(queues)
    }

    async fn status(&self, name: &str) -> Result<QueueStatus, ResourceError> {
        let queues = self.queues().await?;
        let found = queues.into_iter().find(|queue| queue.name == name);
        found.ok_or_else(|| ResourceError::operation(ResourceErrorKind::NotFound))
    }

    /// 写入之后丢掉显示读数：同一秒内紧随的重挂要按新状态决定行内按钮，不能沿用写入前的队列。
    pub(super) fn invalidate(&self) {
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

    fn icon() -> Option<PreEscaped<String>> {
        Some(crate::fly::icons::queues())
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
        let count =
            |name: &str, label: &'static str| NumberColumn::make(name).label(msg(label)).sortable();
        let status = ActionToggleColumn::make("paused")
            .label(msg("fly-queues-status"))
            .state_using(|ctx| !crate::sdui::is_truthy(ctx.get("paused")))
            .on_action(RESUME)
            .off_action(PAUSE)
            .on_label(msg("fly-queues-active"))
            .off_label(msg("fly-queues-paused"))
            .confirm_off(msg("fly-queues-pause-heading"))
            .confirm_off_description(msg("fly-queues-pause-description"))
            .confirm_off_color(Color::Warning)
            .sortable();
        let until = DateColumn::make("paused_until")
            .label(msg("fly-queues-paused-until"))
            .viewer_time_zone()
            .placeholder(until_placeholder);
        Table::make(state)
            .refreshable()
            .column(
                TextColumn::make("name")
                    .label(msg("fly-queues-name"))
                    .nowrap()
                    .sortable(),
            )
            .column(status)
            .column(until)
            .column(count("scheduled", "fly-queues-scheduled"))
            .column(count("queued", "fly-queues-queued"))
            .column(count("running", "fly-queues-running"))
            .column(count("waiting", "fly-queues-waiting"))
            .column(count("unfinished", "fly-queues-unfinished"))
    }

    fn table_defaults() -> TableQuery {
        TableQuery::new()
            .cursor_pagination()
            .with_sort(TableSort::ascending("name"))
    }

    fn form() -> Schema {
        Schema::new()
    }

    fn infolist(record: &Value) -> Infolist {
        let count = |name: &str, label: &'static str| NumberEntry::make(name).label(msg(label));
        Infolist::make(record.clone())
            .columns(1u8)
            .columns_sm(2u8)
            .columns_md(3u8)
            .entry(
                TextEntry::make("name")
                    .label(msg("fly-queues-name"))
                    .copyable(),
            )
            .entry(
                TextEntry::make("paused")
                    .label(msg("fly-queues-status"))
                    .format_state_using(status_text)
                    .badge(),
            )
            .entry(
                TextEntry::make("paused_until")
                    .label(msg("fly-queues-paused-until"))
                    .viewer_time_zone()
                    .placeholder(until_placeholder),
            )
            .entry(count("scheduled", "fly-queues-scheduled"))
            .entry(count("queued", "fly-queues-queued"))
            .entry(count("running", "fly-queues-running"))
            .entry(count("waiting", "fly-queues-waiting"))
            .entry(count("unfinished", "fly-queues-unfinished"))
    }

    fn record_value(record: &Value) -> Value {
        record.clone()
    }

    /// 列表、详情与暂停恢复都是 `ops.queues.*`；动作是否显示仍按队列此刻的状态沿用 `authorize_action`。
    fn procedures() -> Option<ResourceProcedures> {
        Some(
            ResourceProcedures::new()
                .access("ops.queues.access")
                .list("ops.queues.list")
                .find("ops.queues.find")
                .actions("ops.queues.action"),
        )
    }

    fn actions() -> Vec<ResourceAction> {
        let pause = ResourceAction::new(PAUSE, ActionScope::Record)
            .configure(|action| {
                action
                    .label(msg("fly-queues-pause"))
                    .outline()
                    .color(Color::Warning)
            })
            .popconfirm(msg("fly-queues-pause-heading"))
            .confirm_description(msg("fly-queues-pause-description"))
            .confirm_color(Color::Warning)
            .confirm_label(msg("fly-queues-pause"));
        let resume = ResourceAction::new(RESUME, ActionScope::Record)
            .configure(|action| action.label(msg("fly-queues-resume")).color(Color::Warning));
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
        if !self.gate.allows(viewer).await? {
            return Ok(false);
        }
        let paused = self.status(name).await?.paused;
        Ok(match action {
            PAUSE => !paused,
            RESUME => paused,
            _ => false,
        })
    }

    /// 走动作槽位，写成功后立即作废显示读数，重挂时按新状态决定按钮。
    fn run_action(
        &self,
        _viewer: &Viewer,
        action: &str,
        target: &ActionTarget<Self::Id>,
        data: &Value,
    ) -> impl Future<Output = Result<(), ResourceError>> + Send {
        let action = action.to_owned();
        let (id, ids) = crate::fly::resource::action_slot::target(target);
        let data = data.clone();
        async move {
            let name = Self::procedures()
                .and_then(|procedures| procedures.actions)
                .ok_or_else(|| {
                    ResourceError::failed("the queues resource has no action procedure")
                })?;
            crate::fly::resource::action_slot::run(name, action, id, ids, data).await?;
            self.invalidate();
            Ok(())
        }
    }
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
