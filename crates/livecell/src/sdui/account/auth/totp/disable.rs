//! TOTP 停用流程的页面 Schema：当前密码与验证码二选一。两个都空才算不通过，因此判定写在密码字段上，错误只出现一次。

use super::{FIELD_CURRENT_PASSWORD, FIELD_TOTP_CODE, code_field};
use crate::sdui::account::auth::render_submit;
use crate::sdui::schema::{Closure, ClosureCtx, IntoClosure, Rule, Schema, Validator};
use crate::sdui::{Action, RenderSink, TextInput};
use serde_json::Value;

/// 二选一判定的规则 key。用它配合 `validation_message` 覆盖失败文案。
pub const RULE_PASSWORD_OR_CODE: &str = "password_or_code";

/// TOTP 停用表单。停用是降低账号安全等级的操作，因此必须重新证明身份：要么给出当前密码，要么给出一枚当前有效的验证码。
pub struct TotpDisableForm {
    password_label: Closure<String>,
    code_label: Closure<String>,
    requirement_message: Closure<String>,
    helper_text: Option<Closure<String>>,
    submit: Option<Action>,
}

impl TotpDisableForm {
    pub fn make() -> Self {
        Self {
            password_label: crate::sdui::i18n::msg("sdui-totp-current-password"),
            code_label: crate::sdui::i18n::msg("sdui-authentication-code"),
            requirement_message: crate::sdui::i18n::msg("sdui-totp-password-or-code"),
            helper_text: None,
            submit: None,
        }
    }

    closure_builders! {
        password_label(label: String);
        code_label(label: String);
        /// 两个字段都空时的提示文案。
        requirement_message(message: String);
        helper_text(text: String) => Some;
    }

    pub fn submit(mut self, submit: Action) -> Self {
        self.submit = Some(submit);
        self
    }

    pub fn password_field(&self) -> TextInput {
        let field = TextInput::make(FIELD_CURRENT_PASSWORD)
            .password()
            .label(self.password_label.clone())
            .autocomplete("current-password")
            .rule(either_required(FIELD_TOTP_CODE))
            .validation_message(RULE_PASSWORD_OR_CODE, self.requirement_message.clone());
        match &self.helper_text {
            Some(text) => field.helper_text(text.clone()),
            None => field,
        }
    }

    pub fn code_field(&self) -> TextInput {
        code_field(FIELD_TOTP_CODE, self.code_label.clone())
    }

    pub fn schema(&self) -> Schema {
        Schema::new()
            .component(self.password_field())
            .component(self.code_field())
    }

    pub fn validator(&self) -> Validator {
        Validator::new()
            .field(&self.password_field())
            .field(&self.code_field())
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        self.schema().render(ctx, sink);
        render_submit(self.submit.as_ref(), ctx, sink);
    }
}

/// 本字段与 `other` 至少填一个。`password_field` 按规则 key 用 `validation_message` 挂上
/// `requirement_message`，它覆盖这里返回的文案。
fn either_required(other: &'static str) -> Rule {
    Rule::custom_with_key(
        RULE_PASSWORD_OR_CODE,
        move |value: Option<&Value>, ctx: &ClosureCtx<'_>| -> Result<(), String> {
            if has_text(value) || has_text(ctx.get(other)) {
                return Ok(());
            }
            Err(ctx.sdui("sdui-totp-password-or-code"))
        },
    )
}

fn has_text(value: Option<&Value>) -> bool {
    match value {
        Some(Value::String(text)) => !text.trim().is_empty(),
        Some(Value::Null) | None => false,
        Some(_) => true,
    }
}
