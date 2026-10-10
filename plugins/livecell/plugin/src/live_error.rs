use axum::http::StatusCode;
use kxed_core::{AppErr, CallFailure, FailureClass};
use kxed_livecell::LiveError;

/// 页面动作调用 kxed 能力失败时的 `LiveError`，按 [`CallFailure::class`] 判定，与 Fly 的 `resource_error_of` 同一口径：
/// `NotExecuted` 是可重试的 `Unavailable`，`Indeterminate` 与可能已执行的 5xx 是 `Unconfirmed`，其余 `Settled` 按状态码归类。
/// 浏览器只看到固定文案；错误原文可能带连接串与 SQL，不进页面，`source` 只记错误码。
pub fn live_error_of(error: impl Into<AppErr>) -> LiveError {
    let error = error.into();
    let code = error.code().unwrap_or("-").to_owned();
    match error.class() {
        FailureClass::NotExecuted => LiveError::unavailable(code),
        FailureClass::Indeterminate => unconfirmed(code),
        FailureClass::Settled => match error.status() {
            StatusCode::NOT_FOUND | StatusCode::GONE => {
                LiveError::not_found("The record no longer exists.").with_source(code)
            }
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
                LiveError::forbidden("You do not have permission to do this.").with_source(code)
            }
            StatusCode::CONFLICT | StatusCode::PRECONDITION_FAILED => {
                LiveError::conflict("The record was changed by someone else. Reload and try again.")
                    .with_source(code)
            }
            status if status.is_client_error() => {
                LiveError::invalid("The request was rejected. Check the input and try again.")
                    .with_source(code)
            }
            _ if error.may_have_executed() => unconfirmed(code),
            _ => LiveError::unavailable(code),
        },
    }
}

fn unconfirmed(code: String) -> LiveError {
    LiveError::unconfirmed("The operation may have taken effect. Check the result before retrying.")
        .with_source(code)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kxed_core::Reject;
    use kxed_livecell::LiveErrorKind;

    #[test]
    fn each_failure_class_maps_to_the_page_reaction_it_needs() {
        assert_eq!(
            live_error_of(Reject::Busy).kind(),
            LiveErrorKind::Unavailable
        );
        assert_eq!(
            live_error_of(AppErr::internal("boom")).kind(),
            LiveErrorKind::Unconfirmed
        );
        assert_eq!(
            live_error_of(AppErr::not_found("gone")).kind(),
            LiveErrorKind::NotFound
        );
        assert_eq!(
            live_error_of(AppErr::forbidden()).kind(),
            LiveErrorKind::Forbidden
        );
        assert_eq!(
            live_error_of(AppErr::conflict("stale")).kind(),
            LiveErrorKind::Conflict
        );
        assert_eq!(
            live_error_of(AppErr::bad_request("bad")).kind(),
            LiveErrorKind::Invalid
        );
    }

    #[test]
    fn the_page_message_never_carries_the_original_error_text() {
        let error = live_error_of(AppErr::bad_request("postgres://user:secret@db/app"));
        assert!(!error.message().contains("secret"), "{}", error.message());
    }
}
