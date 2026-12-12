//! 认证页面 Schema：登录、TOTP 验证、TOTP 启用与 TOTP 停用。这里只声明字段、HTML 约束与服务端校验规则，凭据校验、会话建立与 RFC 6238 的计算由 handler 与 auth plugin 完成，组件树不执行 SQL。

mod login;
mod totp;

pub use login::{LoginForm, FIELD_PASSWORD, FIELD_REMEMBER, FIELD_USERNAME};
pub use totp::{
    TotpChallengeForm, TotpDisableForm, TotpSetupForm, FIELD_CURRENT_PASSWORD,
    FIELD_RECOVERY_ACKNOWLEDGED, FIELD_TOTP_CODE, FIELD_TOTP_SECRET, FIELD_TOTP_URI,
    RULE_PASSWORD_OR_CODE, TOTP_CODE_LENGTH, TOTP_CODE_PATTERN,
};

use crate::sdui::schema::ClosureCtx;
use crate::sdui::{Action, RenderSink};

/// 提交按钮统一渲染在表单末尾。没有配提交按钮时表单只有字段，由使用者自己在别处放置触发点。
pub(super) fn render_submit(
    submit: Option<&Action>,
    ctx: &ClosureCtx<'_>,
    sink: &mut RenderSink<'_>,
) {
    if let Some(action) = submit {
        action.render_with_context(ctx, sink);
    }
}
