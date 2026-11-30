use crate::auth::{
    AppCtxAuth, AuthMetrics, AuthPlugin, AuthRateLimiter, AuthRateQuotas, AUTH_IDENTIFIER_QUOTA,
    AUTH_IDENTIFIER_SOURCE_QUOTA, AUTH_SOURCE_QUOTA,
};
use crate::security::{RateLimiter, RateQuota, SecurityPlugin};
use kxed_core::plugin::PluginManager;
use kxed_core::{AppCtx, AppErr, ConfigLoader, ProcessTopology, StatusCode};
use std::net::IpAddr;
use std::time::Duration;

fn ip(text: &str) -> Option<IpAddr> {
    Some(text.parse().unwrap())
}

fn status_code(result: Result<(), AppErr>) -> (StatusCode, Option<String>) {
    let error = result.expect_err("expected an error");
    (error.status(), error.code().map(str::to_owned))
}

#[tokio::test]
async fn auth_rate_limiter_enforces_three_dimensions_for_phone_and_email_identifiers() {
    let quotas = AuthRateQuotas::new()
        .with_source(RateQuota::per(
            "test-auth-source",
            6,
            Duration::from_secs(60),
            6,
        ))
        .with_identifier_from_source(RateQuota::per(
            "test-auth-id-src",
            3,
            Duration::from_secs(60),
            3,
        ))
        .with_identifier(RateQuota::per(
            "test-auth-id",
            10,
            Duration::from_secs(300),
            10,
        ));
    let limiter = AuthRateLimiter::new(RateLimiter::process_local()).with_quotas(quotas);
    let phone = "+8613800138000";
    let email = "alice@example.com";

    // 同源+标识维度：同一来源对同一手机号最多 3 次，第 4 次返回 429。
    for _ in 0..3 {
        limiter
            .check_attempt("phone_otp", phone, ip("192.0.2.1"))
            .await
            .unwrap();
    }
    assert_eq!(
        status_code(
            limiter
                .check_attempt("phone_otp", phone, ip("192.0.2.1"))
                .await
        ),
        (
            StatusCode::TOO_MANY_REQUESTS,
            Some("rate_limited".to_owned())
        )
    );

    // 另一来源或另一业务域仍可尝试，不受干扰。
    limiter
        .check_attempt("phone_otp", phone, ip("192.0.2.2"))
        .await
        .unwrap();
    limiter
        .check_attempt("email_login", email, ip("192.0.2.1"))
        .await
        .unwrap();

    // 同一 IPv6 /64 视为同一来源。
    for _ in 0..3 {
        limiter
            .check_attempt("email_login", email, ip("2001:db8::1"))
            .await
            .unwrap();
    }
    assert_eq!(
        status_code(
            limiter
                .check_attempt("email_login", email, ip("2001:db8::ffff"))
                .await
        ),
        (
            StatusCode::TOO_MANY_REQUESTS,
            Some("rate_limited".to_owned())
        )
    );

    // 来源维跨标识：同一来源跨不同手机号打满 6 次后返回 429，另一来源照常放行。
    for index in 0..6 {
        let target = format!("+86139000000{index:02}");
        limiter
            .check_attempt("phone_otp", &target, ip("198.51.100.1"))
            .await
            .unwrap();
    }
    assert_eq!(
        status_code(
            limiter
                .check_attempt("phone_otp", "+8613900000099", ip("198.51.100.1"))
                .await
        ),
        (
            StatusCode::TOO_MANY_REQUESTS,
            Some("rate_limited".to_owned())
        )
    );
    limiter
        .check_attempt("phone_otp", "+8613900000099", ip("198.51.100.2"))
        .await
        .unwrap();
}

#[tokio::test]
async fn saturated_identifier_still_admits_first_attempt_from_a_fresh_source_and_clears_on_success()
{
    let quotas = AuthRateQuotas::new()
        .with_source(RateQuota::per(
            "test-sat-source",
            20,
            Duration::from_secs(60),
            20,
        ))
        .with_identifier_from_source(RateQuota::per(
            "test-sat-id-src",
            3,
            Duration::from_secs(60),
            3,
        ))
        .with_identifier(RateQuota::per(
            "test-sat-id",
            6,
            Duration::from_secs(300),
            6,
        ))
        .with_saturated_pass(RateQuota::per(
            "test-sat-pass",
            1,
            Duration::from_secs(300),
            1,
        ));
    let limiter = AuthRateLimiter::new(RateLimiter::process_local()).with_quotas(quotas);
    let target = "victim@example.com";

    // 两个分散攻击来源各打 3 次，撞满全局 6 次配额。
    for attacker in ["203.0.113.10", "203.0.113.11"] {
        for _ in 0..3 {
            limiter
                .check_attempt("email_login", target, ip(attacker))
                .await
                .unwrap();
        }
    }

    let before = AuthMetrics::login_limit_saturation_total();
    // 新来源首试仍放行（防恶意撞库锁死真实用户），但该来源第二次失败即被 429 拦截。
    limiter
        .check_attempt("email_login", target, ip("203.0.113.200"))
        .await
        .unwrap();
    assert!(AuthMetrics::login_limit_saturation_total() > before);
    assert_eq!(
        status_code(
            limiter
                .check_attempt("email_login", target, ip("203.0.113.200"))
                .await
        ),
        (
            StatusCode::TOO_MANY_REQUESTS,
            Some("rate_limited".to_owned())
        )
    );

    // 另一真实用户来源首试放行并成功后清零全局与同源计数，并退回本次来源占用。
    let legitimate = ip("203.0.113.201");
    limiter
        .check_attempt("email_login", target, legitimate)
        .await
        .unwrap();
    limiter
        .clear_identifier("email_login", target, legitimate)
        .await;

    // 清零后该来源恢复满额，可再次连续尝试。
    for _ in 0..3 {
        limiter
            .check_attempt("email_login", target, legitimate)
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn unknown_identifiers_record_failure_and_input_validation_behave_as_expected() {
    let raw = RateLimiter::process_local();
    let limiter = AuthRateLimiter::new(raw.clone());
    assert_eq!(limiter.quotas().source(), &AUTH_SOURCE_QUOTA);
    assert_eq!(
        limiter.quotas().identifier_from_source(),
        &AUTH_IDENTIFIER_SOURCE_QUOTA
    );
    assert_eq!(limiter.quotas().identifier(), &AUTH_IDENTIFIER_QUOTA);

    let source = ip("192.0.2.55");
    for _ in 0..limiter.quotas().unknown_identifier().burst() {
        limiter.admit_unknown("phone_otp", source).await.unwrap();
    }
    assert_eq!(
        status_code(limiter.admit_unknown("phone_otp", source).await),
        (
            StatusCode::TOO_MANY_REQUESTS,
            Some("rate_limited".to_owned())
        )
    );

    for _ in 0..AUTH_IDENTIFIER_SOURCE_QUOTA.burst() {
        limiter
            .record_failure("fund_password", "user-9", source)
            .await
            .unwrap();
    }
    assert_eq!(
        status_code(
            limiter
                .record_failure("fund_password", "user-9", source)
                .await
        ),
        (
            StatusCode::TOO_MANY_REQUESTS,
            Some("rate_limited".to_owned())
        )
    );
    limiter
        .clear_identifier("fund_password", "user-9", source)
        .await;
    limiter
        .record_failure("fund_password", "user-9", source)
        .await
        .unwrap();

    for bad_scope in ["", "Phone", "phone|otp", "a:b", &"s".repeat(65)] {
        assert_eq!(
            status_code(limiter.check_attempt(bad_scope, "id", source).await),
            (
                StatusCode::BAD_REQUEST,
                Some("auth_invalid_scope".to_owned())
            ),
            "{bad_scope:?}"
        );
    }
    assert_eq!(
        status_code(limiter.check_attempt("phone_otp", "", source).await),
        (
            StatusCode::BAD_REQUEST,
            Some("auth_invalid_identifier".to_owned())
        )
    );
}

#[tokio::test]
async fn app_ctx_auth_rate_limiter_uses_security_plugin_when_registered() {
    let config = ConfigLoader::testing().load().unwrap();
    let mut manager = PluginManager::new();
    manager.provide_framework_state(config).unwrap();
    manager
        .provide_framework_state(ProcessTopology::single_process())
        .unwrap();
    manager.register(SecurityPlugin::new()).unwrap();
    manager.register(AuthPlugin::new()).unwrap();
    manager.boot().await.unwrap();

    let ctx = AppCtx::new(manager.app_state());
    let limiter = ctx.auth_rate_limiter().unwrap();
    limiter
        .check_attempt("phone_otp", "+8613800138001", ip("192.0.2.90"))
        .await
        .unwrap();
    limiter
        .clear_identifier("phone_otp", "+8613800138001", ip("192.0.2.90"))
        .await;

    manager.shutdown().await.unwrap();
}
