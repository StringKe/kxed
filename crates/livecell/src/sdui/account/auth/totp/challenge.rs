//! TOTP 验证页面 Schema：登录第二步，只有一个六位验证码字段。

use super::{code_field, FIELD_TOTP_CODE};
use crate::sdui::account::auth::render_submit;
use crate::sdui::schema::{Closure, ClosureCtx, IntoClosure, Rule, Schema, Validator};
use crate::sdui::{Action, RenderSink, TextInput};

pub struct TotpChallengeForm {
    label: Closure<String>,
    helper_text: Option<Closure<String>>,
    submit: Option<Action>,
}

impl TotpChallengeForm {
    pub fn make() -> Self {
        Self {
            label: crate::sdui::i18n::msg("sdui-authentication-code"),
            helper_text: None,
            submit: None,
        }
    }

    pub fn label(mut self, label: impl IntoClosure<String>) -> Self {
        self.label = label.into_closure();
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

    pub fn code_field(&self) -> TextInput {
        let field = code_field(FIELD_TOTP_CODE, self.label.clone())
            .autofocus()
            .rule(Rule::required());
        match &self.helper_text {
            Some(text) => field.helper_text(text.clone()),
            None => field,
        }
    }

    pub fn schema(&self) -> Schema {
        Schema::new().component(self.code_field())
    }

    pub fn validator(&self) -> Validator {
        Validator::new().field(&self.code_field())
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        self.schema().render(ctx, sink);
        render_submit(self.submit.as_ref(), ctx, sink);
    }
}
