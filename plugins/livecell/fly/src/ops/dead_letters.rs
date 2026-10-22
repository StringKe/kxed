//! 死信页：按失败时间分页列出，单条与批量重放、清除。没有详情页，失败原因直接写在列表里。

use super::gate::{OperatorGate, Read};
use super::{log_write, DeadLetter, QueueAdmin};
use crate::account::{Operators, OperatorsError};
use crate::i18n::{msg, text};
use crate::{
    ActionScope, ActionTarget, ResourceAccess, ResourceAction, ResourceContract, ResourceError,
    ResourceErrorKind, ResourceOperation,
};
use kxed_livecell_sdui::widgets::iso_utc;
use kxed_livecell_sdui::{
    cell_text, Color, DateColumn, PageLanguage, Record, RecordPage, Schema, Table, TableQuery,
    TableState, Text, TextColumn, Viewer,
};
use serde_json::{json, Value};
use std::future::Future;
use std::sync::{Arc, Mutex};

const REPLAY: &str = "replay";
const PURGE: &str = "purge";
const REPLAY_SELECTED: &str = "replay_selected";
const PURGE_SELECTED: &str = "purge_selected";

/// Task id 是记录 id。只对 `operators` 登记的运维开放，其他人在导航里看不到这一页，直接打开得到无权页。
pub struct DeadLettersResource {
    admin: Arc<dyn QueueAdmin>,
    gate: OperatorGate,
    listed: Arc<Mutex<Vec<Value>>>,
}

impl Clone for DeadLettersResource {
    fn clone(&self) -> Self {
        Self {
            admin: self.admin.clone(),
            gate: self.gate.clone(),
            listed: self.listed.clone(),
        }
    }
}

impl DeadLettersResource {
    /// 参数与错误同 [`super::QueuesResource::new`]。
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
            listed: Arc::default(),
        })
    }

    /// 逐条重放：已被别人重放或清除的跳过；遇到其他失败就停下，已重放的不会回到死信里，重试时它们按已处理跳过。
    async fn replay_all(&self, ids: &[String]) -> Result<Vec<String>, ResourceError> {
        let mut replayed = Vec::with_capacity(ids.len());
        for id in ids {
            match self.admin.replay(id).await {
                Ok(_) => replayed.push(id.clone()),
                Err(error) if error.kind() == ResourceErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
        }
        Ok(replayed)
    }
}

impl ResourceContract for DeadLettersResource {
    type Record = Value;
    type Id = String;

    fn label() -> String {
        "Dead letter".to_owned()
    }

    fn plural_label() -> String {
        "Dead letters".to_owned()
    }

    fn localized_label(page: &impl PageLanguage) -> String {
        text(page, "fly-dead-letters-label", &[])
    }

    fn localized_plural_label(page: &impl PageLanguage) -> String {
        text(page, "fly-dead-letters-plural-label", &[])
    }

    fn record_label(record: &Value, _page: &impl PageLanguage) -> String {
        cell_text(record.get("id"))
    }

    fn table(state: &TableState) -> Table {
        let failed_at = DateColumn::make("failed_at")
            .label(msg("fly-dead-letters-failed-at"))
            .viewer_time_zone();
        let unknown = || msg("fly-dead-letters-failure-unknown");
        Table::make(state)
            .column(TextColumn::make("name").label(msg("fly-dead-letters-name")))
            .column(failed_at)
            .column(
                TextColumn::make("failure_code")
                    .label(msg("fly-dead-letters-failure-code"))
                    .placeholder(unknown()),
            )
            .column(
                TextColumn::make("failure")
                    .label(msg("fly-dead-letters-failure"))
                    .placeholder(unknown())
                    .wrap(),
            )
            .column(
                TextColumn::make("id")
                    .label(msg("fly-dead-letters-id"))
                    .copyable(),
            )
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

    /// 只放行列表；死信没有详情页，清除是带确认的动作，不走内置删除。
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

    async fn list(&self, viewer: &Viewer, query: &TableQuery) -> Result<RecordPage, ResourceError> {
        self.gate.require(viewer, Read::Recent).await?;
        let limit = query.per_page() as usize;
        let page = self.admin.dead_letters(query.cursor(), limit).await?;
        let values: Vec<Value> = page.letters.iter().map(value).collect();
        if let Ok(mut listed) = self.listed.lock() {
            listed.clone_from(&values);
        }
        let records = values
            .into_iter()
            .map(|value| Record::new(cell_text(value.get("id")), value));
        Ok(RecordPage::new(records).with_cursors(None, page.next))
    }

    /// 只认最近一次列出的那一页。
    async fn find(&self, viewer: &Viewer, id: &String) -> Result<Value, ResourceError> {
        self.gate.require(viewer, Read::Recent).await?;
        let listed = self.listed.lock().ok();
        let found = listed
            .as_ref()
            .and_then(|listed| listed.iter().find(|row| cell_text(row.get("id")) == *id));
        found
            .cloned()
            .ok_or_else(|| ResourceError::operation(ResourceErrorKind::NotFound))
    }

    fn actions() -> Vec<ResourceAction> {
        let replay = [
            "fly-dead-letters-replay",
            "fly-dead-letters-replay-heading",
            "fly-dead-letters-replay-description",
            "fly-dead-letters-replay-done",
        ];
        let purge = [
            "fly-dead-letters-purge",
            "fly-dead-letters-purge-heading",
            "fly-dead-letters-purge-description",
            "fly-dead-letters-purge-done",
        ];
        let replay_selected = [
            "fly-dead-letters-replay",
            "fly-dead-letters-replay-selected-heading",
            "fly-dead-letters-replay-selected-description",
            "fly-dead-letters-replay-selected-done",
        ];
        let purge_selected = [
            "fly-dead-letters-purge",
            "fly-dead-letters-purge-selected-heading",
            "fly-dead-letters-purge-description",
            "fly-dead-letters-purge-selected-done",
        ];
        vec![
            confirmed(REPLAY, ActionScope::Record, Color::Default, replay),
            confirmed(PURGE, ActionScope::Record, Color::Danger, purge),
            confirmed(
                REPLAY_SELECTED,
                ActionScope::Bulk,
                Color::Default,
                replay_selected,
            ),
            confirmed(
                PURGE_SELECTED,
                ActionScope::Bulk,
                Color::Danger,
                purge_selected,
            ),
        ]
    }

    async fn authorize_action(
        &self,
        viewer: &Viewer,
        action: &str,
        _id: Option<&String>,
    ) -> Result<bool, ResourceError> {
        let known = [REPLAY, PURGE, REPLAY_SELECTED, PURGE_SELECTED].contains(&action);
        Ok(known && self.gate.allows(viewer, Read::Recent).await?)
    }

    /// 写入前重读调用者的角色。单条的目标已不是死信时是找不到；批量里已被处理的跳过。
    async fn run_action(
        &self,
        viewer: &Viewer,
        action: &str,
        target: &ActionTarget<String>,
        _data: &Value,
    ) -> Result<(), ResourceError> {
        self.gate.require(viewer, Read::Fresh).await?;
        let ids: Vec<String> = match (action, target) {
            (REPLAY | PURGE, ActionTarget::Record(id)) => vec![id.clone()],
            (REPLAY_SELECTED | PURGE_SELECTED, ActionTarget::Bulk(ids)) => ids.clone(),
            _ => return Err(ResourceError::operation(ResourceErrorKind::Denied)),
        };
        let applied = match action {
            REPLAY => {
                self.admin.replay(&ids[0]).await?;
                ids
            }
            REPLAY_SELECTED => self.replay_all(&ids).await?,
            _ => {
                let purged = self.admin.purge(&ids).await?;
                if purged == 0 && action == PURGE {
                    return Err(ResourceError::operation(ResourceErrorKind::NotFound));
                }
                ids
            }
        };
        let event = match action {
            REPLAY | REPLAY_SELECTED => "dead_letter.replay",
            _ => "dead_letter.purge",
        };
        let targets: Vec<&str> = applied.iter().map(String::as_str).collect();
        log_write(viewer, event, &targets);
        Ok(())
    }
}

/// 一个动作的按钮、确认标题、说明与成功通知的文案 key；提交按钮与行内按钮同一文案，用户确认的就是看到的那个操作。
type Keys = [&'static str; 4];

fn confirmed(name: &str, scope: ActionScope, color: Color, keys: Keys) -> ResourceAction {
    let [label, heading, description, done] = keys;
    ResourceAction::new(name, scope)
        .configure(|action| {
            action
                .label(msg(label))
                .color(color)
                .requires_confirmation()
                .modal_heading(msg(heading))
                .modal_description(msg(description))
                .modal_submit_label(msg(label))
        })
        .success_notification(Text::msg(done))
}

fn value(letter: &DeadLetter) -> Value {
    json!({
        "id": letter.id,
        "name": letter.name,
        "failed_at": iso_utc(letter.failed_at),
        "failure_code": letter.failure_code,
        "failure": letter.failure,
    })
}
