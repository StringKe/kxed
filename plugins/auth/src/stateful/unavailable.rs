use super::AuthError;
use std::fmt;

/// `AuthError::Unavailable` 的原因类别。对外 503 不带原因，运维只能靠这里的类别定位故障。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum UnavailableCause {
    StoreQuery,
    StoreTimeout,
    StorePoisoned,
    StoreCorrupt,
    ForeignGuard,
    ValidatorTimeout,
    ValidatorMissing,
    ValidatorFailed,
    CookieStore,
    CookieUnbound,
    SessionLayerMissing,
    RequestContextMissing,
    Clock,
    Entropy,
}

impl UnavailableCause {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::StoreQuery => "store_query",
            Self::StoreTimeout => "store_timeout",
            Self::StorePoisoned => "store_poisoned",
            Self::StoreCorrupt => "store_corrupt",
            Self::ForeignGuard => "foreign_guard",
            Self::ValidatorTimeout => "validator_timeout",
            Self::ValidatorMissing => "validator_missing",
            Self::ValidatorFailed => "validator_failed",
            Self::CookieStore => "cookie_store",
            Self::CookieUnbound => "cookie_unbound",
            Self::SessionLayerMissing => "session_layer_missing",
            Self::RequestContextMissing => "request_context_missing",
            Self::Clock => "clock",
            Self::Entropy => "entropy",
        }
    }
}

impl fmt::Display for UnavailableCause {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl AuthError {
    /// 产生 `Unavailable` 的唯一入口：折叠成 503 的同时按类别写一条 warn。
    pub fn unavailable(cause: UnavailableCause) -> Self {
        report(cause, None);
        Self::Unavailable
    }

    /// `detail` 进入日志，调用方只传错误文本或 guard 名，不传记录内容与凭据。
    pub fn unavailable_by(cause: UnavailableCause, detail: impl fmt::Display) -> Self {
        report(cause, Some(&detail));
        Self::Unavailable
    }
}

fn report(cause: UnavailableCause, detail: Option<&dyn fmt::Display>) {
    tracing::warn!(
        cause = cause.as_str(),
        detail = detail.map(tracing::field::display),
        "authentication unavailable"
    );
}
