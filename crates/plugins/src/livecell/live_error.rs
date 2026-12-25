use kxed_core::http::StatusCode;
use kxed_core::{AppErr, CallFailure, FailureClass};
use kxed_livecell::{FieldErrors, LiveError};

/// 页面动作调用 kxed 能力或 procedure 失败时的 `LiveError`，按 [`CallFailure::class`] 判定，与 Fly 的 `into_resource_error` 同一口径：
/// `NotExecuted` 是可重试的 `Unavailable`，`Indeterminate` 与可能已执行的 5xx 是 `Unconfirmed`，其余 `Settled` 按状态码归类。
/// 401/403/404 与 5xx 只给固定文案；409、422 与带 code 的业务 4xx 是应用写给用户的结论，原样传 message 与字段错误。
pub fn into_live_error(error: impl Into<AppErr>) -> LiveError {
    let error = error.into();
    let class = classify(&error);
    let code = error.code().unwrap_or("-").to_owned();
    let message = |fixed: &'static str| match class.business {
        true => error.to_string(),
        false => fixed.to_string(),
    };
    let live = match class.verdict {
        Verdict::Unavailable => LiveError::unavailable(code),
        Verdict::Unconfirmed => unconfirmed(code),
        Verdict::NotFound => LiveError::not_found("The record no longer exists.").with_source(code),
        Verdict::Denied => {
            LiveError::forbidden("You do not have permission to do this.").with_source(code)
        }
        Verdict::Conflict => LiveError::conflict(message(
            "The record was changed by someone else. Reload and try again.",
        ))
        .with_source(code),
        Verdict::Invalid => LiveError::invalid(message(
            "The request was rejected. Check the input and try again.",
        ))
        .with_source(code),
    };
    let live = live.with_fields(field_errors(&error));
    // 机器码与 `/_rpc`、Tauri 的 `ErrorBody.error` 同一个值，页面按它区分结局。
    match error.code() {
        Some(code) => live.with_code(code.to_owned()),
        None => live,
    }
}

/// 页面动作与 Fly Resource 共用的失败分档，`into_live_error` 与 `into_resource_error` 各自只做到自己的错误类型的映射。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Verdict {
    NotFound,
    Denied,
    Conflict,
    Invalid,
    Unconfirmed,
    Unavailable,
}

pub(crate) struct Classified {
    pub verdict: Verdict,
    /// 409、422 与带显式 code 的业务 4xx 是应用写给用户的结论，文案与字段错误原样传；其余只给固定文案。
    pub business: bool,
}

pub(crate) fn classify(error: &AppErr) -> Classified {
    let verdict = match error.class() {
        FailureClass::NotExecuted => Verdict::Unavailable,
        FailureClass::Indeterminate => Verdict::Unconfirmed,
        FailureClass::Settled => match error.status() {
            StatusCode::NOT_FOUND | StatusCode::GONE => Verdict::NotFound,
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => Verdict::Denied,
            StatusCode::CONFLICT | StatusCode::PRECONDITION_FAILED => Verdict::Conflict,
            status if status.is_client_error() => Verdict::Invalid,
            _ if error.may_have_executed() => Verdict::Unconfirmed,
            _ => Verdict::Unavailable,
        },
    };
    let business = error.code().is_some()
        || matches!(
            error.status(),
            StatusCode::CONFLICT | StatusCode::UNPROCESSABLE_ENTITY
        );
    Classified { verdict, business }
}

/// 字段错误的键换成 SDUI 字段路径，页面按这个路径把文案落到字段下方。
fn field_errors(error: &AppErr) -> FieldErrors {
    let mut fields = FieldErrors::new();
    for (field, message) in error.field_errors() {
        fields
            .entry(sdui_field_path(field))
            .or_default()
            .push(message.clone());
    }
    fields
}

/// garde 的字段路径（`items[0].sku`）换成 SDUI 的字段路径（`items.0.sku`）。全仓只有这一处转换，已经是 SDUI 写法的路径原样返回。
pub(crate) fn sdui_field_path(path: &str) -> String {
    let mut converted = String::with_capacity(path.len());
    for symbol in path.chars() {
        match symbol {
            '[' => converted.push('.'),
            ']' => {}
            other => converted.push(other),
        }
    }
    converted.trim_start_matches('.').to_owned()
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
            into_live_error(Reject::Busy).kind(),
            LiveErrorKind::Unavailable
        );
        assert_eq!(
            into_live_error(AppErr::internal("boom")).kind(),
            LiveErrorKind::Unconfirmed
        );
        assert_eq!(
            into_live_error(AppErr::not_found()).kind(),
            LiveErrorKind::NotFound
        );
        assert_eq!(
            into_live_error(AppErr::forbidden()).kind(),
            LiveErrorKind::Forbidden
        );
        assert_eq!(
            into_live_error(AppErr::conflict("stale")).kind(),
            LiveErrorKind::Conflict
        );
        assert_eq!(
            into_live_error(AppErr::bad_request("bad")).kind(),
            LiveErrorKind::Invalid
        );
    }

    #[test]
    fn the_page_message_never_carries_the_original_error_text() {
        let error = into_live_error(AppErr::bad_request("postgres://user:secret@db/app"));
        assert!(!error.message().contains("secret"), "{}", error.message());
    }

    #[test]
    fn business_conclusions_reach_the_page_with_every_field() {
        let rejected = AppErr::new(StatusCode::UNPROCESSABLE_ENTITY, "标题不合格")
            .with_field_error("title", "标题不能为空")
            .with_field_error("priority", "优先级超出范围");
        let error = into_live_error(rejected);
        assert_eq!(error.message(), "标题不合格");
        assert_eq!(error.fields()["title"], ["标题不能为空"]);
        assert_eq!(error.fields()["priority"], ["优先级超出范围"]);
        let paid = AppErr::bad_request("订单已支付").with_code("order_paid");
        assert_eq!(into_live_error(paid).message(), "订单已支付");
        assert_eq!(
            into_live_error(AppErr::conflict("已被占用")).message(),
            "已被占用"
        );
        let denied = AppErr::new(StatusCode::FORBIDDEN, "tenant t-9 lacks note.edit");
        assert!(!into_live_error(denied).message().contains("t-9"));
    }

    #[test]
    fn garde_paths_become_sdui_field_paths_in_one_place() {
        for (garde, sdui) in [
            ("title", "title"),
            ("items[0].sku", "items.0.sku"),
            ("matrix[1][2]", "matrix.1.2"),
            ("[0]", "0"),
            ("items.0.sku", "items.0.sku"),
        ] {
            assert_eq!(sdui_field_path(garde), sdui);
        }
        let rejected = AppErr::new(StatusCode::UNPROCESSABLE_ENTITY, "bad")
            .with_field_error("items[2].qty", "too many");
        assert_eq!(
            into_live_error(rejected).fields()["items.2.qty"],
            ["too many"]
        );
    }

    #[cfg(feature = "livecell-sdui")]
    #[test]
    fn into_live_error_through_record_failure_localizes_in_chinese_and_english() {
        use kxed_livecell::sdui::i18n::{Language, Locale};
        use kxed_livecell::sdui::record_failure;

        let zh = Language::from(Locale::parse("zh-CN").unwrap());
        let en = Language::from(Locale::en());

        let internal = record_failure(into_live_error(AppErr::internal(
            "the audit log source is not registered",
        )))
        .unwrap_err();
        assert!(internal.is_retryable());
        assert!(!internal.message().contains("not registered"));
        assert_eq!(
            internal.localized_message(&zh),
            "操作可能已经生效，请先核对结果再决定是否重试"
        );
        assert_eq!(
            internal.localized_message(&en),
            "The operation may have taken effect. Check the result before retrying."
        );

        let busy = record_failure(into_live_error(Reject::Busy)).unwrap_err();
        assert!(busy.is_retryable());
        assert_eq!(busy.localized_message(&zh), "列表暂时无法加载，请稍后重试");

        let denied = record_failure(into_live_error(AppErr::forbidden())).unwrap_err();
        assert!(denied.is_forbidden());
        assert_eq!(denied.localized_message(&zh), "你没有查看此列表的权限");
    }
}
