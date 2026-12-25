use super::AppErr;
use crate::http::StatusCode;

/// 常用状态码的构造：带文案的三个与 `AppErr::new(StatusCode::X, message)` 完全相同，响应体仍是纯文本 message；`not_found()` 固定为 404 `not_found`。
impl AppErr {
    /// 400：请求本身不合法，例如参数格式错误。
    pub fn bad_request(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, message)
    }

    /// 404 `not_found`：记录不存在，或 Policy 的 `Decision::NotFound` 不让调用方知道它存在；两者逐字节相同，响应不带资源名与 ID。
    /// 要写别的文案时用 `AppErr::new(StatusCode::NOT_FOUND, message)`，但这样就能被区分出来。
    pub fn not_found() -> Self {
        Self::new(StatusCode::NOT_FOUND, "not found").with_code("not_found")
    }

    /// 409：与资源的当前状态冲突，例如重复创建或版本不符。
    pub fn conflict(message: impl Into<String>) -> Self {
        Self::new(StatusCode::CONFLICT, message)
    }

    /// 422：格式正确但业务上不能接受，重发同一请求结果不变。
    pub fn unprocessable(message: impl Into<String>) -> Self {
        Self::new(StatusCode::UNPROCESSABLE_ENTITY, message)
    }

    /// 请求没有所需身份：401，code `unauthorized`。
    pub fn unauthorized() -> Self {
        Self::new(StatusCode::UNAUTHORIZED, "unauthorized").with_code("unauthorized")
    }

    /// 有身份但缺少角色或权限：403，code `forbidden`。
    pub fn forbidden() -> Self {
        Self::new(StatusCode::FORBIDDEN, "forbidden").with_code("forbidden")
    }

    /// 认证存储故障导致身份缺席，与未登录区分：503，code `authentication_unavailable`。
    pub fn authentication_unavailable() -> Self {
        Self::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "authentication unavailable",
        )
        .with_code("authentication_unavailable")
    }

    /// 转到 dispatch、Task 或 Resident 执行的 procedure 超过提交时的授权期限：401，code `authentication_stale`，重试结果不变。
    pub fn authentication_stale() -> Self {
        Self::new(StatusCode::UNAUTHORIZED, "authentication stale")
            .with_code("authentication_stale")
    }

    /// 取角色与权限的依赖故障：503，code `authorization_unavailable`。
    pub fn authorization_unavailable() -> Self {
        Self::new(StatusCode::SERVICE_UNAVAILABLE, "authorization unavailable")
            .with_code("authorization_unavailable")
    }

    /// 请求没有经过框架 pipeline，拿不到 `RequestContext`：503，code `request_context_unavailable`。
    pub(crate) fn request_context_unavailable() -> Self {
        Self::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "framework request context is unavailable",
        )
        .with_code("request_context_unavailable")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CallFailure, FailureClass};

    type Shortcut = fn(&'static str) -> AppErr;

    #[test]
    fn shortcuts_equal_new_with_their_status() {
        let cases: [(Shortcut, StatusCode); 3] = [
            (AppErr::bad_request, StatusCode::BAD_REQUEST),
            (AppErr::conflict, StatusCode::CONFLICT),
            (AppErr::unprocessable, StatusCode::UNPROCESSABLE_ENTITY),
        ];
        for (make, status) in cases {
            let error = make("order o-42");
            assert_eq!(error, AppErr::new(status, "order o-42"));
            assert_eq!(error.code(), None);
            assert_eq!(error.class(), FailureClass::Settled);
        }
        assert_eq!(
            AppErr::not_found(),
            AppErr::new(StatusCode::NOT_FOUND, "not found").with_code("not_found")
        );
    }

    #[test]
    fn details_keep_insertion_order_and_the_last_value_of_a_key() {
        let error = AppErr::conflict("order o-42 is paid")
            .with_detail("order_id", "o-41")
            .with_detail("state", "paid")
            .with_detail("order_id", "o-42");
        let details: Vec<_> = error.details().collect();
        assert_eq!(details, [("order_id", "o-42"), ("state", "paid")]);
        assert_eq!(AppErr::not_found().details().count(), 0);
    }
}
