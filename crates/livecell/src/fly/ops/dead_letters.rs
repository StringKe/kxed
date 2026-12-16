//! 死信页：按失败时间分页列出，单条与批量重放、清除。没有详情页，失败原因直接写在列表里。

use super::gate::OperatorGate;
use crate::fly::i18n::{msg, text};
use crate::fly::{
    ActionScope, ResourceAction, ResourceContract, ResourceError, ResourceProcedures,
};
use crate::sdui::{
    cell_text, Action, BadgeColumn, Color, DateColumn, PageLanguage, PreEscaped, Schema, Table,
    TableQuery, TableSort, TableState, Text, TextColumn, Variant, Viewer,
};
use serde_json::Value;
use std::sync::Arc;

pub const ACTION_MANAGE_DEAD_LETTERS: &str = "Ops::Action::ManageDeadLetters";

const REPLAY: &str = "replay";
const PURGE: &str = "purge";
const REPLAY_SELECTED: &str = "replay_selected";
const PURGE_SELECTED: &str = "purge_selected";

/// Task id 是记录 id。只对 `operators` 登记的运维开放，其他人在导航里看不到这一页，直接打开得到无权页。
#[derive(Clone)]
pub struct DeadLettersResource {
    gate: OperatorGate,
}

impl Default for DeadLettersResource {
    fn default() -> Self {
        Self::new()
    }
}

impl DeadLettersResource {
    /// 创建死信运维资源页，默认按 `Ops::Action::ManageDeadLetters` 经 `kxed_core::auth::Authorizer` 判定。
    pub fn new() -> Self {
        Self {
            gate: OperatorGate::new(ACTION_MANAGE_DEAD_LETTERS),
        }
    }

    pub fn with_action(mut self, action: impl Into<Arc<str>>) -> Self {
        self.gate = OperatorGate::new(action);
        self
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

    fn icon() -> Option<PreEscaped<String>> {
        Some(crate::fly::icons::dead_letters())
    }

    fn empty_heading(page: &impl PageLanguage) -> Option<String> {
        Some(text(page, "fly-dead-letters-empty", &[]))
    }

    fn empty_description(page: &impl PageLanguage) -> Option<String> {
        Some(text(page, "fly-dead-letters-empty-description", &[]))
    }

    fn record_label(record: &Value, _page: &impl PageLanguage) -> String {
        cell_text(record.get("id"))
    }

    fn table(state: &TableState) -> Table {
        let failed_at = DateColumn::make("failed_at")
            .label(msg("fly-dead-letters-failed-at"))
            .viewer_time_zone()
            .sortable();
        let unknown = || msg("fly-dead-letters-failure-unknown");
        Table::make(state)
            .refreshable()
            .column(
                TextColumn::make("name")
                    .label(msg("fly-dead-letters-name"))
                    .nowrap()
                    .sortable(),
            )
            .column(failed_at)
            .column(
                BadgeColumn::make("failure_code")
                    .label(msg("fly-dead-letters-failure-code"))
                    .color(Color::Danger)
                    .placeholder(unknown()),
            )
            .column(
                TextColumn::make("failure")
                    .label(msg("fly-dead-letters-failure"))
                    .placeholder(unknown())
                    .min_width("14rem")
                    .wrap(),
            )
            .column(
                TextColumn::make("id")
                    .label(msg("fly-dead-letters-id"))
                    .nowrap()
                    .copyable(),
            )
    }

    fn table_defaults() -> TableQuery {
        TableQuery::new()
            .cursor_pagination()
            .with_sort(TableSort::descending("failed_at"))
    }

    fn form() -> Schema {
        Schema::new()
    }

    fn record_value(record: &Value) -> Value {
        record.clone()
    }

    /// 列表、详情与重放清除都是 `ops.dead_letters.*`；动作是否显示仍沿用 `authorize_action`。
    fn procedures() -> Option<ResourceProcedures> {
        Some(
            ResourceProcedures::new()
                .access("ops.dead_letters.access")
                .list("ops.dead_letters.list")
                .find("ops.dead_letters.find")
                .actions("ops.dead_letters.action"),
        )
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
            popconfirmed(REPLAY, ActionScope::Record, None, replay),
            popconfirmed(PURGE, ActionScope::Record, Some(Color::Danger), purge),
            confirmed(REPLAY_SELECTED, ActionScope::Bulk, None, replay_selected),
            confirmed(
                PURGE_SELECTED,
                ActionScope::Bulk,
                Some(Color::Danger),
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
        Ok(known && self.gate.allows(viewer).await?)
    }
}

/// 一个动作的按钮、确认标题、说明与成功通知的文案 key；提交按钮与行内按钮同一文案，用户确认的就是看到的那个操作。
type Keys = [&'static str; 4];

/// `danger` 为 `Some` 时触发按钮是该色的实心按钮，确认键同色；`None` 时触发按钮保持资源动作的 default 变体，确认键是主色。
fn trigger(action: Action, danger: Option<Color>) -> Action {
    match danger {
        Some(color) => action.variant(Variant::Filled).color(color),
        None => action,
    }
}

fn popconfirmed(
    name: &str,
    scope: ActionScope,
    danger: Option<Color>,
    keys: Keys,
) -> ResourceAction {
    let [label, heading, description, done] = keys;
    ResourceAction::new(name, scope)
        .configure(|action| trigger(action.label(msg(label)), danger))
        .popconfirm(msg(heading))
        .confirm_description(msg(description))
        .confirm_color(danger.unwrap_or(Color::Primary))
        .confirm_label(msg(label))
        .success_notification(Text::msg(done))
}

fn confirmed(name: &str, scope: ActionScope, danger: Option<Color>, keys: Keys) -> ResourceAction {
    let [label, heading, description, done] = keys;
    ResourceAction::new(name, scope)
        .configure(|action| {
            trigger(action.label(msg(label)), danger)
                .requires_confirmation()
                .modal_heading(msg(heading))
                .modal_description(msg(description))
                .modal_submit_label(msg(label))
        })
        .success_notification(Text::msg(done))
}
