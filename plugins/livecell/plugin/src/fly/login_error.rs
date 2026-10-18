use super::account_error_of;
use kxed_core::{AppErr, StatusCode};
use kxed_livecell_fly::account::AccountError;
use std::time::Duration;

/// 与账户页的 429 用同一个下限；实际窗口由应用的 `AccountService` 决定。
const RATE_LIMITED_RETRY_AFTER: Duration = Duration::from_secs(30);

/// JSON 登录接口里 `AccountService::login` 失败的 `AppErr`：凭据不符 401 `invalid_credentials`（与 auth `with_accounts()` 同一个 code），
/// 限流 429 `rate_limited` 带 30 秒 `Retry-After`，存储或密码运算名额不可用 503 带 1 秒 `Retry-After`；其余变体同 `FlyAdmin`。
/// 管理面把 `InvalidCredentials` 记作 422，登录接口要 401，所以这里另有一张表。
pub fn login_error_of(error: AccountError) -> AppErr {
    match error {
        AccountError::InvalidCredentials => {
            AppErr::new(StatusCode::UNAUTHORIZED, error.to_string())
                .with_code("invalid_credentials")
        }
        AccountError::RateLimited => AppErr::new(StatusCode::TOO_MANY_REQUESTS, error.to_string())
            .with_code("rate_limited")
            .with_retry_after(RATE_LIMITED_RETRY_AFTER),
        AccountError::Unavailable => {
            AppErr::new(StatusCode::SERVICE_UNAVAILABLE, error.to_string())
        }
        other => account_error_of(other),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::header::RETRY_AFTER;
    use axum::response::IntoResponse;

    /// 客户端按状态码、code 与 `Retry-After` 分辨重输密码、稍后再试与服务暂不可用。
    #[test]
    fn login_failures_tell_the_client_what_to_do_next() {
        let refused = login_error_of(AccountError::InvalidCredentials);
        assert_eq!(refused.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(refused.code(), Some("invalid_credentials"));
        assert_eq!(refused.retry_after(), None);

        let limited = login_error_of(AccountError::RateLimited);
        assert_eq!(limited.status(), StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(limited.code(), Some("rate_limited"));
        let response = limited.into_response();
        assert_eq!(response.headers().get(RETRY_AFTER).unwrap(), "30");

        let unavailable = login_error_of(AccountError::Unavailable).into_response();
        assert_eq!(unavailable.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(unavailable.headers().get(RETRY_AFTER).unwrap(), "1");

        let missing = login_error_of(AccountError::NotMember);
        assert_eq!(missing.status(), StatusCode::NOT_FOUND);
    }
}
