//! `AccountError` 到 `AppErr` 的表，`FlyAdmin`、`fly` 命令与 JSON 登录共用；`AccountError` 属于不依赖 kxed-core 的 Fly，两个 crate 之间写不出 `From`，所以转换放在这一层。

use kxed_core::{AppErr, StatusCode};
use kxed_livecell::fly::account::{AccountError, MAX_ACCOUNT_NAME_CHARS};
use std::time::Duration;

/// 用户名已被占用时 `AppErr` 的 code，并发开户的调用方据此改为取已有账户。
/// 与 auth `with_accounts()` 同一种失败用 auth 的 code，管两套账户表的脚本按一个 code 判断；只有 Fly 有的失败带 `fly_` 前缀，名字规则还管显示名、租户与角色，不同于 auth 的 `invalid_username`。
pub const USERNAME_TAKEN_CODE: &str = "username_taken";
pub(super) const PASSWORD_TOO_SHORT_CODE: &str = "password_too_short";
pub(super) const INVALID_NAME_CODE: &str = "fly_invalid_name";
/// 账户存在但不是租户成员的 404，与账户不存在的 404 靠它区分。
pub(super) const MEMBER_NOT_FOUND_CODE: &str = "fly_member_not_found";
/// 改角色或移出会让租户里不再有管理员的 409。
pub(super) const LAST_MANAGER_CODE: &str = "fly_last_manager_conflict";
/// 管理面按 id 指定的租户不存在；脚本据此与账户不存在、不是成员的 404 区分。
pub(super) const TENANT_NOT_FOUND_CODE: &str = "fly_tenant_not_found";
/// `admin_for` 越权与当前登录状态不能执行的 403，与表单令牌失效的 `csrf_token_mismatch` 区分。
pub(super) const DENIED_CODE: &str = "fly_account_denied";
/// 与 session 的 CSRF 拒绝同一种失败，同码。
const CSRF_REJECTED_CODE: &str = "csrf_token_mismatch";
/// 账户在这次操作期间被并发改动的 409，与用户名占用、外键引用和最后一个管理员的 409 区分。
const CONFLICT_CODE: &str = "fly_account_conflict";
const ACCOUNT_REFERENCED_CODE: &str = "account_referenced";
const PROTECTED_ACCOUNT_CODE: &str = "fly_account_protected_conflict";
const WRONG_DATABASE_CODE: &str = "account_transaction_database_mismatch";
/// auth 账户表的同类失败是 `auth_unavailable`；Fly 的账户 service 可以由应用替换，原因不止认证存储，所以带 `fly_` 前缀。
pub(super) const UNAVAILABLE_CODE: &str = "fly_account_unavailable";
const RATE_LIMITED_CODE: &str = "rate_limited";
/// 与账户页的 429 用同一个下限；实际窗口由 `AccountService` 决定。
const RATE_LIMITED_RETRY_AFTER: Duration = Duration::from_secs(30);

/// `AccountError` 自己的文案面向登录页，这里换成管理面的说法；密码被拒的最短长度只有 `FlyAdmin` 知道，由它另行覆盖。
pub(crate) fn account_error_of(error: AccountError) -> AppErr {
    match error {
        AccountError::NotFound => AppErr::new(StatusCode::NOT_FOUND, "the account does not exist"),
        AccountError::NotMember => AppErr::new(
            StatusCode::NOT_FOUND,
            "the account is not a member of the tenant",
        )
        .with_code(MEMBER_NOT_FOUND_CODE),
        AccountError::LastManager => AppErr::conflict(
            "the change would leave the tenant without a member holding a manager role; nothing was changed",
        )
        .with_code(LAST_MANAGER_CODE),
        AccountError::Denied => AppErr::new(
            StatusCode::FORBIDDEN,
            "the acting account is not allowed to make this account change; nothing was changed",
        )
        .with_code(DENIED_CODE),
        AccountError::CsrfRejected => {
            AppErr::new(StatusCode::FORBIDDEN, error.to_string()).with_code(CSRF_REJECTED_CODE)
        }
        AccountError::Conflict => {
            AppErr::conflict("the account changed while this ran; check it and run again")
                .with_code(CONFLICT_CODE)
        }
        AccountError::UsernameTaken => {
            AppErr::conflict("the username is already taken").with_code(USERNAME_TAKEN_CODE)
        }
        AccountError::PasswordRejected => {
            AppErr::unprocessable("the password does not meet the account service's length rule")
                .with_code(PASSWORD_TOO_SHORT_CODE)
        }
        AccountError::InvalidName => AppErr::unprocessable(format!(
            "the username, display name, tenant id, tenant name or member role is empty, starts or ends with a space, is longer than {MAX_ACCOUNT_NAME_CHARS} characters, or contains control or invisible characters; a tenant id also cannot contain a slash or be . or .."
        ))
        .with_code(INVALID_NAME_CODE),
        AccountError::Referenced => AppErr::conflict(
            "other rows still reference the account through a foreign key; delete them first, nothing was changed",
        )
        .with_code(ACCOUNT_REFERENCED_CODE),
        AccountError::WrongDatabase => AppErr::wiring(
            "the transaction is not on the database of the account table; open it with ctx.db()?.begin_write(), nothing was changed",
        )
        .with_code(WRONG_DATABASE_CODE),
        AccountError::ProtectedAccount => AppErr::conflict(
            "this account is protected and cannot be disabled or deleted; nothing was changed",
        )
        .with_code(PROTECTED_ACCOUNT_CODE),
        AccountError::Unavailable => AppErr::new(
            StatusCode::SERVICE_UNAVAILABLE,
            format!("{error}; the warn log names the cause, and a missing table or column means the migrations have not run (migrate up)"),
        )
        .with_code(UNAVAILABLE_CODE),
        AccountError::RateLimited => AppErr::new(StatusCode::TOO_MANY_REQUESTS, error.to_string())
            .with_code(RATE_LIMITED_CODE)
            .with_retry_after(RATE_LIMITED_RETRY_AFTER),
        // 管理面按 id 操作，没有登录表单：自写 service 在这里返回凭据错误，是这次提交的输入不被接受。
        AccountError::InvalidCredentials => AppErr::unprocessable(error.to_string()),
        AccountError::SignedOut => AppErr::new(StatusCode::UNAUTHORIZED, error.to_string()),
        AccountError::ChallengeInvalid => AppErr::new(StatusCode::UNAUTHORIZED, error.to_string())
            .with_code("invalid_login_challenge"),
        _ => AppErr::internal(error.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kxed_core::http::header::RETRY_AFTER;
    use kxed_core::http::response::IntoResponse;
    use kxed_core::{CallFailure, FailureClass};

    /// 退出码由状态码决定：存储不可用是 503（69），其余各自落在 401、403、404、409、422、429 与 500 上。
    #[test]
    fn account_errors_keep_their_status() {
        for (error, status) in [
            (AccountError::Denied, StatusCode::FORBIDDEN),
            (AccountError::CsrfRejected, StatusCode::FORBIDDEN),
            (AccountError::NotFound, StatusCode::NOT_FOUND),
            (AccountError::NotMember, StatusCode::NOT_FOUND),
            (AccountError::LastManager, StatusCode::CONFLICT),
            (AccountError::Conflict, StatusCode::CONFLICT),
            (AccountError::UsernameTaken, StatusCode::CONFLICT),
            (
                AccountError::PasswordRejected,
                StatusCode::UNPROCESSABLE_ENTITY,
            ),
            (AccountError::InvalidName, StatusCode::UNPROCESSABLE_ENTITY),
            (AccountError::Unavailable, StatusCode::SERVICE_UNAVAILABLE),
            (AccountError::RateLimited, StatusCode::TOO_MANY_REQUESTS),
            (AccountError::Referenced, StatusCode::CONFLICT),
            (
                AccountError::WrongDatabase,
                StatusCode::INTERNAL_SERVER_ERROR,
            ),
            (
                AccountError::InvalidCredentials,
                StatusCode::UNPROCESSABLE_ENTITY,
            ),
            (AccountError::SignedOut, StatusCode::UNAUTHORIZED),
            (AccountError::ChallengeInvalid, StatusCode::UNAUTHORIZED),
        ] {
            assert_eq!(account_error_of(error).status(), status, "{error:?}");
        }
        let invalid = account_error_of(AccountError::ChallengeInvalid);
        assert_eq!(invalid.code(), Some("invalid_login_challenge"));
        let last = account_error_of(AccountError::LastManager);
        assert_eq!(last.code(), Some(LAST_MANAGER_CODE));
    }

    /// 同为 403 与 409 的几种失败各有 code，脚本读 `--json` 的 code 就能分出越权、令牌失效与并发改动。
    #[test]
    fn forbidden_and_conflict_carry_their_code() {
        let code = |error| account_error_of(error).code().map(str::to_owned);
        assert_eq!(code(AccountError::Denied).as_deref(), Some(DENIED_CODE));
        let denied = account_error_of(AccountError::Denied).to_string();
        assert!(
            denied.contains("not allowed") && !denied.contains("sign in"),
            "{denied}"
        );
        let csrf = code(AccountError::CsrfRejected);
        assert_eq!(csrf.as_deref(), Some(CSRF_REJECTED_CODE));
        assert_eq!(code(AccountError::Conflict).as_deref(), Some(CONFLICT_CODE));
        assert_ne!(
            code(AccountError::Conflict),
            code(AccountError::UsernameTaken)
        );
    }

    /// 命令的 `--json` 与 JSON 客户端按 code 分辨稍后再试与服务暂不可用，不必按状态码猜；限流与登录入口同样带 `Retry-After`。
    #[test]
    fn limits_and_outages_carry_a_code() {
        let limited = account_error_of(AccountError::RateLimited);
        assert_eq!(limited.code(), Some(RATE_LIMITED_CODE));
        let response = limited.into_response();
        assert_eq!(response.headers().get(RETRY_AFTER).unwrap(), "30");
        let unavailable = account_error_of(AccountError::Unavailable);
        assert_eq!(unavailable.code(), Some(UNAVAILABLE_CODE));
        let response = unavailable.into_response();
        assert_eq!(response.headers().get(RETRY_AFTER).unwrap(), "1");
    }

    /// 用户名占用与密码不合规各有自己的文案与 code，运维与脚本不必猜是哪一个。
    #[test]
    fn a_taken_username_and_a_rejected_password_are_told_apart() {
        let taken = account_error_of(AccountError::UsernameTaken);
        let rejected = account_error_of(AccountError::PasswordRejected);
        assert_eq!(taken.code(), Some(USERNAME_TAKEN_CODE));
        assert!(taken.to_string().contains("already taken"), "{taken}");
        assert_ne!(rejected.code(), taken.code());
        assert!(!rejected.to_string().contains("username"), "{rejected}");
        let referenced = account_error_of(AccountError::Referenced);
        assert_eq!(referenced.code(), Some(ACCOUNT_REFERENCED_CODE));
        let elsewhere = account_error_of(AccountError::WrongDatabase);
        assert_eq!(elsewhere.code(), Some(WRONG_DATABASE_CODE));
        // 与 auth `delete_user_within` 的同码失败同一分类：接线错误重试也不会成，幂等重试与 durable 投递不重发。
        assert_eq!(elsewhere.class(), FailureClass::Settled);
        assert!(!elsewhere.may_have_executed());
        let missing = account_error_of(AccountError::NotFound);
        let outsider = account_error_of(AccountError::NotMember);
        assert!(missing.to_string().contains("does not exist"), "{missing}");
        assert_eq!(outsider.code(), Some(MEMBER_NOT_FOUND_CODE));
        assert!(outsider.to_string().contains("not a member"), "{outsider}");
    }
}
