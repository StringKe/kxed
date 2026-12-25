//! handler 的 `Json`、`Query`、`Form`、`Path`：直接重导出原生 `crate::http::extract` 提取器，解析失败统一返回带 `error` 码的 JSON `AppErr`。

#[cfg(test)]
use crate::handler::AppErr;
#[cfg(test)]
use crate::http::StatusCode;

pub use crate::http::extract::{Form, Json, Path, Query};

/// 5xx 是路由模板与提取类型不符这类服务端缺陷：原文带 Rust 类型名，只进 error 日志，响应体与其余 5xx 一样固定，code 照留便于定位。
#[cfg(test)]
#[track_caller]
pub(super) fn rejected(status: StatusCode, message: String, code: &'static str) -> AppErr {
    if status.is_server_error() {
        AppErr::wiring(message).with_code(code)
    } else {
        AppErr::new(status, message).with_code(code)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CallFailure, FailureClass};

    #[test]
    fn a_server_side_rejection_is_settled_and_not_executed() {
        let wiring = rejected(
            StatusCode::INTERNAL_SERVER_ERROR,
            "missing path params".to_owned(),
            "invalid_path",
        );
        assert_eq!(wiring.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(wiring.class(), FailureClass::Settled);
        assert!(!wiring.may_have_executed());
        assert_eq!(CallFailure::code(&wiring), "invalid_path");
    }
}
