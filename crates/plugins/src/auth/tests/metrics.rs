use super::support::*;
use crate::auth::{AuthMetrics, AuthOutcome, AuthPolicy};
use axum::http::StatusCode;
use jsonwebtoken::Algorithm;
use tower::ServiceExt;

#[tokio::test]
async fn every_authentication_result_is_counted_under_the_primary_guard() {
    let (router, mut manager) = boot(repository(AuthPolicy::Anonymous, &[], 8_192)).await;
    let metrics = manager.app_state().require::<AuthMetrics>().unwrap();
    let text = metrics.render_metrics();
    for outcome in AuthOutcome::ALL {
        let series = format!(
            "kxed_auth_decisions_total{{guard=\"user\",outcome=\"{}\"}} 0",
            outcome.as_str()
        );
        assert!(text.contains(&series), "{series} missing from\n{text}");
    }

    let valid = token(Algorithm::HS256, KEY, Some("main"));
    let forged = token(
        Algorithm::HS256,
        b"a different signing secret with enough bytes",
        Some("main"),
    );
    let mut conflicting = request("/private", Some(&valid));
    add_bearer(&mut conflicting, &format!("Bearer {valid}"));
    let cases = [
        (request("/private", None), StatusCode::OK),
        (request("/private", Some(&valid)), StatusCode::OK),
        (request("/private", Some(&forged)), StatusCode::UNAUTHORIZED),
        (conflicting, StatusCode::BAD_REQUEST),
        (request("/files/%2e%2e", None), StatusCode::BAD_REQUEST),
    ];
    for (request, expected) in cases {
        let response = router.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), expected);
    }

    for outcome in [
        AuthOutcome::Anonymous,
        AuthOutcome::Authenticated,
        AuthOutcome::Unauthorized,
        AuthOutcome::Conflict,
        AuthOutcome::BadRequest,
    ] {
        assert_eq!(metrics.decisions_total("user", outcome), 1, "{outcome:?}");
    }
    assert_eq!(metrics.decisions_total("user", AuthOutcome::Unavailable), 0);
    assert!(
        metrics
            .render_metrics()
            .contains("kxed_auth_decisions_total{guard=\"user\",outcome=\"unauthorized\"} 1\n")
    );
    manager.shutdown().await.unwrap();
}
