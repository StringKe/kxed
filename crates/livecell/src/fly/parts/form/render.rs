//! `FlyForm` 的渲染配置与自由表单外壳装配。

use super::FlyForm;
use super::confirm_view::FormConfirmView;
use super::shell::{FormShell, render_form_shell};
use crate::fly::i18n;
use crate::sdui::{Button, Color, Link, RenderCtx, Schema, SchemaComponent, SchemaNode, Text};
use kxed_view::RenderSsr;

/// 控制 `FlyForm::render` 的底部提交区与按钮形态；默认带主提交按钮「保存」、无强制取消链接。
#[derive(Default)]
pub struct FlyFormRender {
    submit_label: Option<Text>,
    submit_button: Option<Button>,
    read_only: bool,
    cancel: Option<Link>,
    extra_actions: Vec<SchemaNode>,
    operation: Option<&'static str>,
}

impl FlyFormRender {
    pub fn new() -> Self {
        Self::default()
    }

    /// 自定义主提交按钮文案（默认 `Text::msg("fly-save")`）。
    #[must_use]
    pub fn submit_label(mut self, label: impl Into<Text>) -> Self {
        self.submit_label = Some(label.into());
        self.submit_button = None;
        self
    }

    value_builders! {
        /// 传入完整定制的主提交按钮；动作目标仍由 `FlyForm::submit_action` 自动绑定。
        #[must_use]
        submit_button(button: Button) => submit_button = Some(button);
        /// 隐藏提交按钮，供只读权限态或纯展示表单使用。
        #[must_use]
        without_submit() => read_only = true;
        /// 按权限布尔值切换只读态：`true` 时隐藏主提交按钮。
        #[must_use]
        with_read_only(read_only: bool) => read_only = read_only;
        /// 可选取消链接；默认不展示，避免设置页与独立工具页出现无意义的「取消回列表」。
        #[must_use]
        cancel(link: Link) => cancel = Some(link);
    }

    /// 在底部操作区追加自定义按钮或控件。
    #[must_use]
    pub fn extra_action(mut self, component: impl SchemaComponent + 'static) -> Self {
        self.extra_actions.push(SchemaNode::component(component));
        self
    }

    /// 批量追加底部附加操作节点。
    #[must_use]
    pub fn extra_actions(mut self, nodes: impl IntoIterator<Item = SchemaNode>) -> Self {
        self.extra_actions.extend(nodes);
        self
    }

    #[must_use]
    pub fn operation(mut self, operation: &'static str) -> Self {
        self.operation = Some(operation);
        self
    }
}

impl FlyForm {
    /// 渲染表单外壳：自动写入恢复签章、绑定 `upload_page` 上下文、并在回读失败时切换为「刷新记录」主按钮。
    pub fn render<'a>(
        &'a self,
        ctx: RenderCtx<'a>,
        schema: Schema,
        options: FlyFormRender,
    ) -> impl RenderSsr + 'a {
        self.version.remember(&ctx, self.version_field.as_deref());
        if let Some((page_key, record_id)) = &self.upload_page {
            crate::store::rendered::upload_page(Some(page_key.clone()), record_id.clone());
        }
        let submit = if self.refresh_pending {
            Some(
                Button::make(i18n::text(&ctx, "fly-reload-record", &[]))
                    .action(self.reload_action.clone())
                    .color(Color::Primary),
            )
        } else if options.read_only {
            None
        } else if let Some(button) = options.submit_button {
            Some(button.action(self.submit_action.clone()))
        } else {
            let label = options
                .submit_label
                .as_ref()
                .map(|text| i18n::label(&ctx, text))
                .unwrap_or_else(|| i18n::text(&ctx, "fly-save", &[]));
            Some(
                Button::make(label)
                    .action(self.submit_action.clone())
                    .color(Color::Primary),
            )
        };
        let pending_confirm = self
            .pending_confirm
            .as_ref()
            .map(|pending| FormConfirmView {
                confirm: &pending.confirm,
                confirm_action: self.confirm_action_name(),
                cancel_action: self.cancel_confirm_action_name(),
            });
        for watched in self.form.watched_fields() {
            let full = match self.scope.as_deref() {
                Some(scope) => format!("{scope}.{watched}"),
                None => watched,
            };
            crate::store::local::read(move || full);
        }
        render_form_shell(
            ctx,
            FormShell {
                schema,
                scope: self.scope.as_deref(),
                key: Some(self.form_key()),
                submit,
                cancel: options.cancel,
                extra_actions: options.extra_actions,
                error: self.form_error.as_deref(),
                unsaved: self.is_dirty(),
                local_choices: !self.form.has_wildcard_watcher(),
                confirm_leave: self.confirm_leave && !options.read_only,
                validate_submit: !self.refresh_pending,
                submit_any_step: self.submit_any_step,
                fallback_operation: options.operation.unwrap_or("form"),
                pending_confirm,
            },
        )
    }
}
