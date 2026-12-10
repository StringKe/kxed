//! 内置全局 `forbid` 安全护栏策略（最高优先级，应用无法覆盖或绕过）。

pub const BUILTIN_FORBID_RESTRICTED_TOKEN_ID: &str = "builtin-forbid-restricted-token-out-of-scope";
pub const BUILTIN_FORBID_IMPERSONATOR_SENSITIVE_ID: &str =
    "builtin-forbid-impersonator-sensitive-account-actions";

pub const AUTH_ACTION_CHANGE_PASSWORD: &str = "Auth::Action::\"ChangePassword\"";
pub const AUTH_ACTION_MANAGE_TWO_FACTOR: &str = "Auth::Action::\"ManageTwoFactor\"";
pub const AUTH_ACTION_DELETE_ACCOUNT: &str = "Auth::Action::\"DeleteAccount\"";

/// 返回框架内置全局 `forbid` 护栏策略源码。
/// 拒绝越权受限 Token 以及模拟会话下的高危账户操作。
pub fn builtin_guardrail_policies() -> &'static str {
    r#"
@id("builtin-forbid-restricted-token-out-of-scope")
forbid(principal, action, resource)
when {
    context.is_restricted_token &&
    !(context.token_abilities.contains(context.action_id))
};

@id("builtin-forbid-impersonator-sensitive-account-actions")
forbid(
    principal,
    action in [
        Auth::Action::"ChangePassword",
        Auth::Action::"ManageTwoFactor",
        Auth::Action::"DeleteAccount"
    ],
    resource
) when {
    context has impersonator
};
"#
}
