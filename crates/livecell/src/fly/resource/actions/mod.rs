mod backend;
mod builders;
mod bulk;
mod column_bindings;
mod detail_section;
mod each;
pub(crate) mod each_preview;
mod execute;
mod header;
mod header_control;
mod inline_slot;
mod modal_options;
mod presentation;
mod preview;
mod procedure;
mod row_control;
mod standalone;
mod standalone_preview;
mod state;
mod submit;
mod target;
#[cfg(test)]
mod tests;
pub(crate) mod transfer;

pub(crate) use backend::{
    ActionBackend, ActionDispatch, RawActionTarget, RawOperationRequest, run_inline_backend,
};
use builders::PopconfirmConfig;
pub use bulk::{BulkItemFailure, BulkReport};
pub(crate) use execute::ActionOutcome;
pub(crate) use header::{HEADER_ACTION_LIMIT, PageHeader, pack_header_controls};
pub(crate) use header_control::{HeaderControl, build_header_control};
pub(crate) use inline_slot::{collect_detail_actions, collect_schema_actions};
pub(crate) use presentation::ROW_ACTIONS_WIDTH;
pub(crate) use procedure::Judge;
pub(crate) use row_control::{RowDelete, RowLink};
pub(crate) use state::{ActionState, action_key_for_namespace, method_for_namespace};
pub(crate) use submit::{apply_action_call_error, apply_preset_values};
pub(crate) use transfer::ActionKind;
pub use transfer::{ExportAction, ImportAction};

use crate::fly::ResourceError;
use crate::fly::i18n;
use crate::sdui::{
    Action, Closure, ClosureCtx, Dehydrator, IntoSchema, Modal, PageLanguage, Popconfirm, Schema,
    SchemaSource, Text, ToggleAction, Validator,
};
use serde_json::{Map, Value};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActionScope {
    Page,
    Record,
    Bulk,
}

/// 目标由页面核对记录范围后构造；service 不从 modal 字段或 metadata 取记录身份。
#[derive(Clone, Debug)]
pub enum ActionTarget<I> {
    Page,
    Record(I),
    Bulk(Vec<I>),
}

#[derive(Clone)]
pub struct ResourceAction {
    name: String,
    scope: ActionScope,
    kind: ActionKind,
    export_format: Option<String>,
    query_link: Option<Closure<String>>,
    action: Action,
    validator: Option<Validator>,
    dehydrator: Option<Dehydrator>,
    success: Option<Text>,
    success_with: Option<Closure<String>>,
    dispatch: ActionDispatch,
    popconfirm: Option<PopconfirmConfig>,
    custom_popconfirm: Option<Popconfirm>,
    toggle: Option<ToggleAction>,
    modal: Option<Modal>,
    with_preview: bool,
    preview_submit_label: Option<Closure<String>>,
    preview_confirm_label: Option<Closure<String>>,
    value_field: Option<String>,
    preset_values: Map<String, Value>,
    column_only: bool,
    also_in_row_actions: bool,
    in_toolbar: bool,
    in_more_menu: bool,
    detail_section: Option<String>,
    also_bulk: bool,
    visibility_rules: Vec<Closure<bool>>,
    chrome_configured: bool,
}

impl ResourceAction {
    /// 页面级动作的便捷构造器，等价于 `ResourceAction::new(name, ActionScope::Page)`。
    pub fn page(name: impl Into<String>) -> Self {
        Self::new(name, ActionScope::Page)
    }

    pub fn new(name: impl Into<String>, scope: ActionScope) -> Self {
        let name = name.into();
        assert!(
            !name.is_empty()
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')),
            "resource action name must be a nonempty identifier"
        );
        Self {
            action: Action::make(format!("$resource.action.{name}")),
            name,
            scope,
            kind: ActionKind::Custom,
            export_format: None,
            query_link: None,
            validator: None,
            dehydrator: None,
            success: None,
            success_with: None,
            dispatch: ActionDispatch::HostContract,
            popconfirm: None,
            custom_popconfirm: None,
            toggle: None,
            modal: None,
            with_preview: false,
            preview_submit_label: None,
            preview_confirm_label: None,
            value_field: None,
            preset_values: Map::new(),
            column_only: false,
            also_in_row_actions: false,
            in_toolbar: false,
            in_more_menu: false,
            detail_section: None,
            also_bulk: false,
            visibility_rules: Vec::new(),
            chrome_configured: false,
        }
    }

    /// 绑定 procedure：放行由它的 `admit` 一页判一次，执行时调用它，不经 `authorize_action` 与 `run_action`。
    pub fn run(mut self, procedure: impl Into<&'static str>) -> Self {
        self.dispatch = ActionDispatch::Procedure(procedure.into());
        self
    }

    pub(crate) fn with_backend(mut self, backend: std::sync::Arc<dyn ActionBackend>) -> Self {
        if backend.has_preview() {
            self.with_preview = true;
        }
        self.dispatch = ActionDispatch::Operation(backend);
        self
    }

    pub(crate) fn backend(&self) -> Option<&std::sync::Arc<dyn ActionBackend>> {
        self.dispatch.backend()
    }

    /// 外观复用 SDUI，事件目标、参数与 modal key 由 Fly 绑定。
    pub fn configure(mut self, configure: impl FnOnce(Action) -> Action) -> Self {
        let method = self.method();
        self.action = configure(self.action).action(method);
        self.chrome_configured = true;
        if let Some(mut toggle) = self.toggle.take() {
            *toggle.chrome_mut() = self.action.chrome().clone();
            self.toggle = Some(toggle);
        }
        self
    }

    /// 不设时按 modal 表单派生，没有 modal 时不校验任何字段。
    pub fn validator(mut self, validator: Validator) -> Self {
        self.validator = Some(validator);
        self
    }

    /// 不设时按 modal 表单派生，没有 modal 时提交面是空对象。
    pub fn dehydrator(mut self, dehydrator: Dehydrator) -> Self {
        self.dehydrator = Some(dehydrator);
        self
    }

    /// 执行成功后的通知，写出对象与结果（如「已停用用户」）；`Text::msg(key)` 按页面语言取文案。
    /// 不设时是通用的「操作已完成」。
    pub fn success_notification(mut self, text: impl Into<Text>) -> Self {
        self.success = Some(text.into());
        self.success_with = None;
        self
    }

    pub(crate) fn success_text(&self, page: &impl PageLanguage) -> String {
        if let Some(dynamic) = &self.success_with {
            let ctx = ClosureCtx::empty();
            return dynamic.get(&ctx);
        }
        match &self.success {
            Some(text) => i18n::label(page, text),
            None => i18n::text(page, "fly-action-completed", &[]),
        }
    }

    pub(crate) fn submit_validator(&self) -> Validator {
        self.validator
            .clone()
            .unwrap_or_else(|| Validator::from_schema(self.modal_form()))
    }

    pub(crate) fn submit_dehydrator(&self) -> Dehydrator {
        self.dehydrator
            .clone()
            .unwrap_or_else(|| Dehydrator::from_schema(self.modal_form()))
    }

    pub(crate) fn modal_shows(&self, error: &ResourceError) -> bool {
        let Some(form) = self.action.modal_form() else {
            return false;
        };
        let Some(field) = error.field() else {
            return true;
        };
        let names: std::collections::BTreeSet<String> =
            crate::sdui::schema::derived::plain_fields(form)
                .into_iter()
                .map(|entry| entry.name)
                .collect();
        match error.field_errors().is_empty() {
            true => names.contains(field),
            false => error.field_errors().keys().all(|name| names.contains(name)),
        }
    }

    fn modal_form(&self) -> SchemaSource {
        self.action
            .modal_form()
            .unwrap_or_else(|| Schema::new().into_schema())
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub const fn scope(&self) -> ActionScope {
        self.scope
    }

    pub(crate) const fn kind(&self) -> ActionKind {
        self.kind
    }

    pub(crate) fn export_format(&self) -> Option<&str> {
        self.export_format.as_deref()
    }

    /// 供 `authorize_action` 使用的动作名：多格式导出动作共享 `"export"` 权限点。
    pub(crate) fn authorize_name(&self) -> &str {
        match self.kind {
            ActionKind::Export => transfer::EXPORT,
            ActionKind::Import => transfer::IMPORT,
            ActionKind::Custom | ActionKind::QueryLink => &self.name,
        }
    }

    /// 作用于勾选的多行：列表有这类动作时表格带勾选列。
    pub(crate) const fn is_bulk(&self) -> bool {
        matches!(self.scope, ActionScope::Bulk) || self.also_bulk
    }

    /// Record 动作同时进表格勾选后的批量栏：对选中的每一行各调一次同名 `authorize_action` 与 `run_action`（目标是 `ActionTarget::Record`），授权层不用另设批量动作名，回执汇总成功与失败条数及失败原因。
    /// 只对 `ActionScope::Record` 有意义，其他范围调用直接 panic。
    #[must_use]
    pub fn also_bulk(mut self) -> Self {
        assert!(
            self.scope == ActionScope::Record,
            "also_bulk() only applies to ActionScope::Record actions, `{}` is {:?}",
            self.name,
            self.scope
        );
        self.also_bulk = true;
        self
    }

    pub(crate) const fn bound_procedure(&self) -> Option<&'static str> {
        self.dispatch.bound_procedure()
    }

    pub(crate) const fn is_in_more_menu(&self) -> bool {
        self.in_more_menu
    }

    pub(crate) const fn is_in_toolbar(&self) -> bool {
        self.in_toolbar
    }

    pub(crate) fn is_rendered_in(&self, ctx: &ClosureCtx<'_>) -> bool {
        self.is_visible_in(ctx) && self.action.is_rendered(ctx)
    }

    pub(crate) fn preset_values(&self) -> &Map<String, Value> {
        &self.preset_values
    }

    pub(crate) fn has_toggle(&self) -> bool {
        self.toggle.is_some()
    }

    pub(crate) const fn has_preview(&self) -> bool {
        self.with_preview
    }

    pub(crate) fn apply_preview_to_modal(&self, mut modal: Modal) -> Modal {
        if !self.with_preview {
            return modal;
        }
        modal = modal.with_preview();
        if let Some(label) = &self.preview_submit_label {
            modal = modal.preview_submit_label(label.clone());
        }
        if let Some(label) = &self.preview_confirm_label {
            modal = modal.preview_confirm_label(label.clone());
        }
        modal
    }

    pub(crate) fn preview_method(method: &str) -> String {
        format!("{method}.preview")
    }
    pub(crate) fn preview_back_method(method: &str) -> String {
        format!("{method}.preview_back")
    }
    pub fn method(&self) -> String {
        format!("$resource.action.{}", self.name)
    }
    /// 行级 key 带规范化后的记录身份，两个同名 modal 不会共用输入。
    pub fn key(&self, record: Option<&str>) -> String {
        record.map_or_else(|| self.method(), |r| format!("{}:{r}", self.method()))
    }
}

pub(super) fn target_ids<I: std::fmt::Display>(target: &ActionTarget<I>) -> Vec<String> {
    match target {
        ActionTarget::Page => Vec::new(),
        ActionTarget::Record(id) => vec![id.to_string()],
        ActionTarget::Bulk(ids) => ids.iter().map(ToString::to_string).collect(),
    }
}
