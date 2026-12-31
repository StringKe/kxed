//! 脱离 `ResourceContract` 的有状态表单控制器：封装 `FormState`、乐观锁与重挂恢复、`Select::options_async`、
//! 脏态与离开确认、保存后回读刷新保护、字段错与表单错回显及上传上下文绑定。

pub(crate) mod confirm;
pub(crate) mod confirm_view;
mod lifecycle;
mod render;
pub(crate) mod shell;
pub(crate) mod version;

pub(crate) use confirm::expired_confirm_message;
pub use confirm::{
    ACTION_SAVE_CANCEL_CONFIRM, ACTION_SAVE_CONFIRM, FormConfirm, PendingSaveConfirm,
};
pub use lifecycle::{FlyFormOutcome, FlyFormSubmitRejection};
pub use render::FlyFormRender;
pub use version::DraftVersion;

use crate::fly::resource::ACTION_SAVE;
use crate::sdui::{
    ComponentEvent, ComponentOperation, EventCtx, FieldChange, FormChangeCtx, FormState,
    LiveResult, Schema, SchemaEventOutcome, Text,
};
use serde_json::{Map, Value};

/// `FlyForm` 默认的保存动作名，与 `Resource` 表单保持一致。
pub const ACTION_FORM_SAVE: &str = ACTION_SAVE;
/// 保存成功但回读失败后，用户触发受保护只读刷新的默认动作名。
pub const ACTION_FORM_RELOAD: &str = "$resource.reload";

/// 独立有状态表单积木，可用于全站设置页、分维度表单页、调试工具表单页及同页多表单场景。
pub struct FlyForm {
    form: FormState,
    scope: Option<String>,
    record: Value,
    version_field: Option<String>,
    version: DraftVersion,
    form_error: Option<String>,
    pending_confirm: Option<PendingSaveConfirm>,
    refresh_pending: bool,
    upload_page: Option<(String, Option<String>)>,
    submit_action: String,
    reload_action: String,
    confirm_leave: bool,
    submit_any_step: bool,
    success_notification: Option<Text>,
}

impl FlyForm {
    /// 创建顶层表单控制器（默认启用未保存离开确认与「已保存更改」成功提示）。
    pub fn new() -> Self {
        Self {
            form: FormState::new(),
            scope: None,
            record: Value::Object(Map::new()),
            version_field: None,
            version: DraftVersion::default(),
            form_error: None,
            pending_confirm: None,
            refresh_pending: false,
            upload_page: None,
            submit_action: ACTION_FORM_SAVE.to_owned(),
            reload_action: ACTION_FORM_RELOAD.to_owned(),
            confirm_leave: true,
            submit_any_step: true,
            success_notification: Some(Text::msg("fly-changes-saved")),
        }
    }

    /// 创建作用域隔离的表单控制器，便于同页挂载多个互不冲突的表单。
    pub fn scoped(scope: impl Into<String>) -> Self {
        let scope = scope.into();
        assert!(
            !scope.is_empty()
                && scope
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-')),
            "fly form scope must be a nonempty identifier"
        );
        let submit_action = format!("$form.{scope}.save");
        let reload_action = format!("$form.{scope}.reload");
        Self {
            form: FormState::scoped(scope.clone()),
            scope: Some(scope),
            submit_action,
            reload_action,
            ..Self::new()
        }
    }

    /// 开启乐观锁与重挂版本校验；提交时自动附带该版本列。
    #[must_use]
    pub fn version_field(mut self, field: impl Into<String>) -> Self {
        self.set_version_field(Some(field.into()));
        self
    }

    pub fn set_version_field(&mut self, field: Option<String>) {
        self.version_field = field.filter(|name| !name.is_empty());
    }

    #[must_use]
    pub fn submit_action(mut self, action: impl Into<String>) -> Self {
        self.submit_action = action.into();
        self
    }

    #[must_use]
    pub fn reload_action(mut self, action: impl Into<String>) -> Self {
        self.reload_action = action.into();
        self
    }

    /// 绑定文件上传上下文（页标识与可选记录键），渲染时自动写入渲染期上传槽位。
    #[must_use]
    pub fn upload_page(mut self, page_key: impl Into<String>, record_id: Option<String>) -> Self {
        self.set_upload_page(Some(page_key.into()), record_id);
        self
    }

    pub fn set_upload_page(&mut self, page_key: Option<String>, record_id: Option<String>) {
        self.upload_page = page_key
            .filter(|key| !key.is_empty())
            .map(|key| (key, record_id));
    }

    #[must_use]
    pub fn with_confirm_leave(mut self, enabled: bool) -> Self {
        self.confirm_leave = enabled;
        self
    }

    /// 关闭未保存离开确认，适合检索筛选、调试签名器等无需拦离开的工具表单。
    #[must_use]
    pub fn without_confirm_leave(self) -> Self {
        self.with_confirm_leave(false)
    }

    #[must_use]
    pub fn with_submit_any_step(mut self, allow: bool) -> Self {
        self.submit_any_step = allow;
        self
    }

    /// 分步表单禁止在最后一步之前提前提交。
    #[must_use]
    pub fn without_submit_any_step(self) -> Self {
        self.with_submit_any_step(false)
    }

    /// 设置保存成功后的提示文案（默认 `Text::msg("fly-changes-saved")`）。
    #[must_use]
    pub fn success_notification(mut self, text: impl Into<Text>) -> Self {
        self.success_notification = Some(text.into());
        self
    }

    /// 关闭自动保存成功通知，适合计算类或自定义提示的表单。
    #[must_use]
    pub fn without_success_notification(mut self) -> Self {
        self.success_notification = None;
        self
    }

    /// 注册指定字段的服务端值变化回调（与 `.live()` 联动）。
    #[must_use]
    pub fn on_change<F>(mut self, field: impl Into<String>, handler: F) -> Self
    where
        F: FnMut(&FieldChange, &mut FormChangeCtx<'_, '_>) + Send + Sync + 'static,
    {
        self.form.watch(field, handler);
        self
    }

    /// 注册任意普通字段的服务端值变化回调。
    #[must_use]
    pub fn on_any_change<F>(mut self, handler: F) -> Self
    where
        F: FnMut(&FieldChange, &mut FormChangeCtx<'_, '_>) + Send + Sync + 'static,
    {
        self.form.watch_any(handler);
        self
    }

    pub fn watch<F>(&mut self, field: impl Into<String>, handler: F) -> &mut Self
    where
        F: FnMut(&FieldChange, &mut FormChangeCtx<'_, '_>) + Send + Sync + 'static,
    {
        self.form.watch(field, handler);
        self
    }

    pub fn watch_any<F>(&mut self, handler: F) -> &mut Self
    where
        F: FnMut(&FieldChange, &mut FormChangeCtx<'_, '_>) + Send + Sync + 'static,
    {
        self.form.watch_any(handler);
        self
    }

    /// 用一份取值同步重置表单与版本基准；不加载异步选项。
    pub fn fill(&mut self, initial: Value) {
        if let Some(field) = self.version_field.as_deref() {
            self.version.set_expected(initial[field].clone());
        }
        self.record = initial.clone();
        self.form.fill(initial);
        self.version.saved();
        self.refresh_pending = false;
        self.form_error = None;
        self.pending_confirm = None;
    }

    /// 清空全部状态，通常在权限撤销或终局错误时调用。
    pub fn clear(&mut self) {
        self.form = match &self.scope {
            Some(scope) => FormState::scoped(scope.clone()),
            None => FormState::new(),
        };
        self.record = Value::Object(Map::new());
        self.version.reset();
        self.form_error = None;
        self.pending_confirm = None;
        self.refresh_pending = false;
    }

    /// 认领属于本表单的字段更新并触发已注册的服务端变化回调；字段变更时自动清空挂起的保存确认态。
    pub fn handle_event(
        &mut self,
        event: &ComponentEvent,
        ctx: &mut EventCtx<'_>,
    ) -> Option<FieldChange> {
        let change = self.form.handle_event(event, ctx)?;
        confirm::discard_stale_confirm(&mut self.pending_confirm, Some(&change));
        Some(change)
    }

    /// 认领本表单事件并调度字段自声明同步/异步联动、远程选项搜索与 `depends_on` 级联刷新。
    pub async fn handle_schema_event(
        &mut self,
        schema: &Schema,
        event: &ComponentEvent,
        ctx: &mut EventCtx<'_>,
    ) -> LiveResult<SchemaEventOutcome> {
        let outcome = self.form.handle_schema_event(schema, event, ctx).await?;
        confirm::discard_stale_confirm(&mut self.pending_confirm, outcome.change());
        Ok(outcome)
    }

    pub fn is_submit_event(&self, event: &ComponentEvent) -> bool {
        matches!(event.operation, ComponentOperation::Call { .. })
            && event.target == self.submit_action
    }

    pub fn is_reload_event(&self, event: &ComponentEvent) -> bool {
        matches!(event.operation, ComponentOperation::Call { .. })
            && event.target == self.reload_action
    }

    /// 供组件 `schema_state()` 返回：scoped 表单自动将初值挂在作用域键下并把异步选项按 `{scope}.{field}` 抬到顶层。
    pub fn state(&self) -> Value {
        let Some(scope) = &self.scope else {
            return self.form.state();
        };
        let mut root = Map::new();
        root.insert(scope.clone(), self.form.initial().clone());
        let async_options = self.form.async_options();
        if !async_options.is_empty() {
            let mut scoped_options = Map::with_capacity(async_options.len());
            for (field, options) in async_options {
                scoped_options.insert(format!("{scope}.{field}"), options.clone());
            }
            root.insert(
                crate::sdui::fields::select::async_options::ASYNC_OPTIONS_KEY.to_owned(),
                Value::Object(scoped_options),
            );
        }
        Value::Object(root)
    }

    pub fn form_state(&self) -> &FormState {
        &self.form
    }

    pub fn form_state_mut(&mut self) -> &mut FormState {
        &mut self.form
    }

    pub fn record(&self) -> &Value {
        &self.record
    }

    pub fn scope(&self) -> Option<&str> {
        self.scope.as_deref()
    }

    pub fn submit_action_name(&self) -> &str {
        &self.submit_action
    }

    pub fn reload_action_name(&self) -> &str {
        &self.reload_action
    }

    pub fn is_dirty(&self) -> bool {
        !self.refresh_pending && (self.form.is_dirty() || self.version.is_restored())
    }

    pub const fn is_refresh_pending(&self) -> bool {
        self.refresh_pending
    }

    pub const fn requires_reload(&self) -> bool {
        self.version.requires_reload()
    }

    pub fn form_error(&self) -> Option<&str> {
        self.form_error.as_deref()
    }

    pub fn set_form_error(&mut self, error: Option<String>) {
        self.form_error = error;
    }

    pub fn version_expected(&self) -> &Value {
        self.version.expected()
    }

    pub(super) fn form_key(&self) -> String {
        match &self.scope {
            Some(scope) => self.version.form_key(&format!("fly-form-{scope}")),
            None => self.version.form_key("fly-form"),
        }
    }
}

impl Default for FlyForm {
    fn default() -> Self {
        Self::new()
    }
}
