//! 错误码注册表：每个机器码只登记一次，状态码与说明随它进 `_describe`、OpenAPI 与生成的客户端。

use kxed_core::{AppErr, StatusCode};
use serde::Serialize;

/// 用 [`crate::procedure::error_code!`] 声明；`#[mutation(errors = [ORDER_PAID])]` 把它列进该 procedure 的描述。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct ErrorCode {
    pub code: &'static str,
    pub status: u16,
    pub description: &'static str,
}

impl ErrorCode {
    #[doc(hidden)]
    pub const fn new(code: &'static str, status: u16, description: &'static str) -> Self {
        Self {
            code,
            status,
            description,
        }
    }

    /// 带这个码与它登记的状态码的错误。
    pub fn err(self, message: impl Into<String>) -> AppErr {
        let status = StatusCode::from_u16(self.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        AppErr::new(status, message).with_code(self.code)
    }
}

impl From<ErrorCode> for AppErr {
    fn from(code: ErrorCode) -> Self {
        code.err(code.description)
    }
}

#[doc(hidden)]
pub struct RegisteredErrorCode(pub &'static ErrorCode);

inventory::collect!(RegisteredErrorCode);

/// 全部登记的错误码，按码排序。
pub fn error_codes() -> Vec<&'static ErrorCode> {
    let mut codes: Vec<&'static ErrorCode> = inventory::iter::<RegisteredErrorCode>
        .into_iter()
        .map(|registered| registered.0)
        .collect();
    codes.sort_by_key(|code| code.code);
    codes.dedup_by_key(|code| code.code);
    codes
}

/// 启动期核对：同一个码只登记一种状态码与说明，码只用 `[a-z0-9_]`，状态码是 4xx 或 5xx。
pub fn validate_error_codes() -> Result<(), String> {
    let mut all: Vec<&'static ErrorCode> = inventory::iter::<RegisteredErrorCode>
        .into_iter()
        .map(|registered| registered.0)
        .collect();
    all.sort_by_key(|code| code.code);
    for code in &all {
        let valid = !code.code.is_empty()
            && code
                .code
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_');
        if !valid || !(400..600).contains(&code.status) {
            return Err(format!(
                "error code `{}` must be non-empty [a-z0-9_] with a 4xx or 5xx status, got {}",
                code.code, code.status
            ));
        }
    }
    for pair in all.windows(2) {
        if pair[0].code == pair[1].code && pair[0] != pair[1] {
            return Err(format!(
                "error code `{}` is declared twice with different status or description",
                pair[0].code
            ));
        }
    }
    Ok(())
}

/// `error_code!(pub ORDER_PAID = "order_paid", 409, "order is already paid");`
#[macro_export]
macro_rules! error_code {
    ($vis:vis $name:ident = $code:literal, $status:literal, $description:literal $(;)?) => {
        $vis const $name: $crate::procedure::ErrorCode =
            $crate::procedure::ErrorCode::new($code, $status, $description);
        $crate::procedure::__inventory::submit! {
            $crate::procedure::RegisteredErrorCode(&$name)
        }
    };
}

crate::procedure::error_code!(pub VALIDATION_FAILED = "validation_failed", 422, "input failed validation; `fields` and `violations` say which");
crate::procedure::error_code!(pub UNAUTHORIZED = "unauthorized", 401, "no identity or the credential is no longer valid");
crate::procedure::error_code!(pub FORBIDDEN = "forbidden", 403, "the caller lacks the role, permission or policy grant");
crate::procedure::error_code!(pub NOT_FOUND = "not_found", 404, "the procedure or record does not exist or is hidden from the caller");
crate::procedure::error_code!(pub RATE_LIMITED = "rate_limited", 429, "the quota is used up; retry after `retry_after` seconds");
crate::procedure::error_code!(pub INVALID_JSON = "invalid_json", 400, "the input is not valid JSON for this procedure");
crate::procedure::error_code!(pub APP_ERROR = "app_error", 500, "an error without a specific code; `status` carries the HTTP meaning");
crate::procedure::error_code!(pub AUTHENTICATION_UNAVAILABLE = "authentication_unavailable", 503, "the credential store cannot be reached; retry later");
crate::procedure::error_code!(pub AUTHENTICATION_EXPIRED = "authentication_expired", 401, "the session ended while a stream was open");
crate::procedure::error_code!(pub AUTH_PASSWORD_CONFIRMATION_REQUIRED = "auth_password_confirmation_required", 403, "the procedure needs a recent password confirmation");
crate::procedure::error_code!(pub TRANSPORT_UNSUPPORTED = "procedure_not_supported_on_transport", 400, "this transport cannot carry the procedure's delivery or idempotency needs");
