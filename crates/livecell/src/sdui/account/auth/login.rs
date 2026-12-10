//! 登录页面 Schema：用户名、密码与「记住我」。凭据校验与会话建立不在这里，组件只声明字段、HTML 约束与服务端校验规则；提交 handler 把 `remember` 字段交给 `kxed_plugin_auth::LoginOptions::remember`，期限按 `auth.stateful.remember_lifetime`。

use super::submit_html;
use crate::sdui::schema::{Closure, ClosureCtx, IntoClosure, Rule, Schema, Validator};
use crate::sdui::{Action, Checkbox, Html, TextInput};

pub const FIELD_USERNAME: &str = "username";
pub const FIELD_PASSWORD: &str = "password";
pub const FIELD_REMEMBER: &str = "remember";

/// 登录表单。认证是用户名加密码加可选 TOTP，产品边界不做邮件，因此没有邮箱字段，也没有找回密码、邮箱验证与邮件 MFA 的入口。
pub struct LoginForm {
    username_label: Closure<String>,
    username_placeholder: Option<Closure<String>>,
    password_label: Closure<String>,
    remember_label: Closure<String>,
    remember: bool,
    revealable: bool,
    username_rules: Vec<Rule>,
    password_rules: Vec<Rule>,
    submit: Option<Action>,
}

impl LoginForm {
    pub fn make() -> Self {
        Self {
            username_label: crate::sdui::i18n::msg("sdui-login-username"),
            username_placeholder: None,
            password_label: crate::sdui::i18n::msg("sdui-login-password"),
            remember_label: crate::sdui::i18n::msg("sdui-login-remember"),
            remember: true,
            revealable: true,
            username_rules: Vec::new(),
            password_rules: Vec::new(),
            submit: None,
        }
    }

    pub fn username_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.username_label = label.into_closure();
        self
    }

    pub fn username_placeholder(mut self, placeholder: impl IntoClosure<String>) -> Self {
        self.username_placeholder = Some(placeholder.into_closure());
        self
    }

    pub fn password_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.password_label = label.into_closure();
        self
    }

    pub fn remember_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.remember_label = label.into_closure();
        self
    }

    /// 去掉「记住我」，用于不提供长期登录的产品；登录 handler 也就不传 `LoginOptions::remember`。
    pub fn without_remember(mut self) -> Self {
        self.remember = false;
        self
    }

    /// 给密码框加明文切换按钮（默认已开启）。
    pub fn revealable(mut self) -> Self {
        self.revealable = true;
        self
    }

    /// 隐藏密码框的明文切换按钮。
    pub fn without_revealable(mut self) -> Self {
        self.revealable = false;
        self
    }

    /// 追加用户名的校验规则，例如长度上限或字符集。
    pub fn username_rule(mut self, rule: Rule) -> Self {
        self.username_rules.push(rule);
        self
    }

    pub fn password_rule(mut self, rule: Rule) -> Self {
        self.password_rules.push(rule);
        self
    }

    /// 提交按钮。动作名与参数由使用者决定，组件只负责把它渲染在表单末尾。
    pub fn submit(mut self, submit: Action) -> Self {
        self.submit = Some(submit);
        self
    }

    pub fn username_field(&self) -> TextInput {
        let mut field = TextInput::make(FIELD_USERNAME)
            .label(self.username_label.clone())
            .autocomplete("username webauthn")
            .autofocus()
            .rule(Rule::required());
        if let Some(placeholder) = &self.username_placeholder {
            field = field.placeholder(placeholder.clone());
        }
        field.rules(self.username_rules.clone())
    }

    pub fn password_field(&self) -> TextInput {
        let field = TextInput::make(FIELD_PASSWORD)
            .password()
            .label(self.password_label.clone())
            .autocomplete("current-password")
            .rule(Rule::required())
            .rules(self.password_rules.clone());
        if self.revealable {
            field.revealable()
        } else {
            field
        }
    }

    pub fn remember_field(&self) -> Checkbox {
        Checkbox::make(FIELD_REMEMBER).label(self.remember_label.clone())
    }

    /// 表单字段本身，不含提交按钮。需要把字段嵌进别的布局时用它。
    pub fn schema(&self) -> Schema {
        let schema = Schema::new()
            .component(self.username_field())
            .component(self.password_field());
        if self.remember {
            schema.component(self.remember_field())
        } else {
            schema
        }
    }

    /// 写库之前跑一遍规则。它与渲染读的是同一份声明，两侧结论因此一致。
    pub fn validator(&self) -> Validator {
        Validator::new()
            .field(&self.username_field())
            .field(&self.password_field())
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>) -> Html {
        Html::fragment([
            self.schema().render(ctx),
            submit_html(self.submit.as_ref(), ctx),
        ])
    }
}
