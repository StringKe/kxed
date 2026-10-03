//! TOTP 停用流程的页面 Schema：当前密码与验证码二选一。
//! 两个都空才算不通过，因此判定写在密码字段上，错误只出现一次。

use super::{code_field, FIELD_CURRENT_PASSWORD, FIELD_TOTP_CODE};
use crate::account::auth::submit_html;
use crate::schema::{Closure, ClosureCtx, IntoClosure, Rule, Schema, Validator};
use crate::{Action, Html, TextInput};
use serde_json::Value;

/// 二选一判定的规则 key。用它配合 `validation_message` 覆盖失败文案。
pub const RULE_PASSWORD_OR_CODE: &str = "password_or_code";

/// TOTP 停用表单。停用是降低账号安全等级的操作，因此必须重新证明身份：
/// 要么给出当前密码，要么给出一枚当前有效的验证码。
pub struct TotpDisable {
    password_label: Closure<String>,
    code_label: Closure<String>,
    requirement_message: Closure<String>,
    helper_text: Option<Closure<String>>,
    submit: Option<Action>,
}

impl TotpDisable {
    pub fn make() -> Self {
        Self {
            password_label: Closure::value("Current password".to_string()),
            code_label: Closure::value("Authentication code".to_string()),
            requirement_message: Closure::value(
                "Enter your current password or an authentication code.".to_string(),
            ),
            helper_text: None,
            submit: None,
        }
    }

    pub fn password_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.password_label = label.into_closure();
        self
    }

    pub fn code_label(mut self, label: impl IntoClosure<String>) -> Self {
        self.code_label = label.into_closure();
        self
    }

    /// 两个字段都空时的提示文案。
    pub fn requirement_message(mut self, message: impl IntoClosure<String>) -> Self {
        self.requirement_message = message.into_closure();
        self
    }

    pub fn helper_text(mut self, text: impl IntoClosure<String>) -> Self {
        self.helper_text = Some(text.into_closure());
        self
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

    pub fn render(&self) -> Html {
        self.render_with_context(&ClosureCtx::empty())
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>) -> Html {
        Html::fragment([
            self.schema().render(ctx),
            submit_html(self.submit.as_ref(), ctx),
        ])
    }
}

/// 本字段与 `other` 至少填一个。默认文案由 `validation_message` 按规则 key 覆盖，
/// 因此这里返回的兜底文字只在使用者没有覆盖时出现。
fn either_required(other: &'static str) -> Rule {
    Rule::custom_with_key(
        RULE_PASSWORD_OR_CODE,
        move |value: Option<&Value>, ctx: &ClosureCtx<'_>| -> Result<(), String> {
            if has_text(value) || has_text(ctx.get(other)) {
                return Ok(());
            }
            Err("Enter your current password or a verification code.".to_string())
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
