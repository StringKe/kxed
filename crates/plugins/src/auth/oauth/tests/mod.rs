#[cfg(feature = "testing")]
mod flow;
#[cfg(feature = "auth-sqlite")]
mod indexes;
#[cfg(feature = "testing")]
mod jwks;
#[cfg(feature = "testing")]
mod oidc;
#[cfg(feature = "testing")]
mod providers;
#[cfg(feature = "testing")]
mod redirect;
mod scope_and_tx;
#[cfg(feature = "testing")]
mod state_store;
mod store;
#[cfg(feature = "testing")]
mod support;
mod telegram;

use super::OAuthError;
use kxed_core::{AppErr, CallFailure, FailureClass, StatusCode};

#[test]
fn oauth_errors_map_to_expected_http_status_and_codes() {
    let cases = [
        (
            OAuthError::invalid_config("missing jwks_uri"),
            StatusCode::INTERNAL_SERVER_ERROR,
            "auth_invalid_oauth_config",
            FailureClass::Settled,
        ),
        (
            OAuthError::StateMismatch,
            StatusCode::UNAUTHORIZED,
            "auth_oauth_state_mismatch",
            FailureClass::Settled,
        ),
        (
            OAuthError::StateExpired,
            StatusCode::UNAUTHORIZED,
            "auth_oauth_state_expired",
            FailureClass::Settled,
        ),
        (
            OAuthError::StateReplayed,
            StatusCode::UNAUTHORIZED,
            "auth_oauth_state_rejected",
            FailureClass::Settled,
        ),
        (
            OAuthError::RedirectUriMismatch,
            StatusCode::UNAUTHORIZED,
            "auth_oauth_redirect_uri_mismatch",
            FailureClass::Settled,
        ),
        (
            OAuthError::NonceMismatch,
            StatusCode::UNAUTHORIZED,
            "auth_oauth_nonce_mismatch",
            FailureClass::Settled,
        ),
        (
            OAuthError::InvalidSignature,
            StatusCode::UNAUTHORIZED,
            "auth_oauth_signature_rejected",
            FailureClass::Settled,
        ),
        (
            OAuthError::AuthDateExpired,
            StatusCode::UNAUTHORIZED,
            "auth_oauth_auth_date_expired",
            FailureClass::Settled,
        ),
        (
            OAuthError::JwksRateLimited,
            StatusCode::SERVICE_UNAVAILABLE,
            "auth_oauth_jwks_rate_limited",
            FailureClass::NotExecuted,
        ),
        (
            OAuthError::AlreadyLinked,
            StatusCode::CONFLICT,
            "auth_oauth_conflict",
            FailureClass::Settled,
        ),
        (
            OAuthError::LastLoginFactor,
            StatusCode::CONFLICT,
            "auth_oauth_last_factor_forbidden",
            FailureClass::Settled,
        ),
        (
            OAuthError::EmailNotVerified,
            StatusCode::FORBIDDEN,
            "auth_oauth_email_rejected",
            FailureClass::Settled,
        ),
        (
            OAuthError::NotFound,
            StatusCode::NOT_FOUND,
            "auth_oauth_not_found",
            FailureClass::Settled,
        ),
        (
            OAuthError::EntropyUnavailable,
            StatusCode::SERVICE_UNAVAILABLE,
            "random_unavailable",
            FailureClass::NotExecuted,
        ),
    ];
    for (error, status, code, class) in cases {
        assert_eq!(error.code(), code);
        assert_eq!(error.class(), class);
        let app_error = AppErr::from(error);
        assert_eq!((app_error.status(), app_error.code()), (status, Some(code)));
    }
    let config_err = AppErr::from(OAuthError::invalid_config("secret detail"));
    assert_eq!(config_err.to_string(), "internal error");
}
