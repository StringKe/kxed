use super::support::{boot, config, request, send, GUARD};
use crate::authz::{AuthorizationMetrics, AuthorizationOutcome};
use axum::http::{HeaderValue, Method, StatusCode};
use kxed_core::testing::RunningPluginHarness;

async fn status(
    harness: &RunningPluginHarness,
    method: Method,
    path: &str,
    identity: Option<(&str, &str)>,
) -> StatusCode {
    let mut request = request(
        method,
        path,
        identity.map(|(_, subject)| (subject, Some("tenant-a"))),
    );
    if let Some((guard, _)) = identity {
        request
            .headers_mut()
            .insert(&GUARD, HeaderValue::from_str(guard).unwrap());
    }
    send(harness.http(), request).await.status()
}

#[tokio::test]
async fn every_http_decision_is_counted_per_guard_and_outcome() {
    let mut harness = boot(config()).await;
    let metrics = harness.require_state::<AuthorizationMetrics>().unwrap();
    let text = metrics.render_metrics();
    for guard in ["admin", "user"] {
        for outcome in AuthorizationOutcome::ALL {
            let series = format!(
                "kxed_authz_decisions_total{{guard=\"{guard}\",outcome=\"{}\"}} 0",
                outcome.as_str()
            );
            assert!(text.contains(&series), "{series} missing from\n{text}");
        }
    }

    let user = Some(("user", "alice"));
    assert_eq!(
        status(&harness, Method::GET, "/direct", user).await,
        StatusCode::OK
    );
    assert_eq!(
        status(&harness, Method::GET, "/admin/blocked", user).await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        status(&harness, Method::GET, "/direct", None).await,
        StatusCode::UNAUTHORIZED
    );
    let lowercase = Method::from_bytes(b"get").unwrap();
    assert_eq!(
        status(&harness, lowercase, "/direct", user).await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        status(&harness, Method::GET, "/files/%2e%2e/private", user).await,
        StatusCode::BAD_REQUEST
    );
    let failing_grants = Some(("admin", "3"));
    assert_eq!(
        status(&harness, Method::GET, "/reports", failing_grants).await,
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(
        status(&harness, Method::GET, "/public/info", None).await,
        StatusCode::OK
    );

    let count = |guard, outcome| metrics.decisions_total(guard, outcome);
    assert_eq!(count("user", AuthorizationOutcome::Allow), 1);
    assert_eq!(count("user", AuthorizationOutcome::Deny), 1);
    assert_eq!(count("user", AuthorizationOutcome::Unauthorized), 1);
    assert_eq!(count("user", AuthorizationOutcome::BadRequest), 2);
    assert_eq!(count("admin", AuthorizationOutcome::Unavailable), 1);
    assert_eq!(count("admin", AuthorizationOutcome::Allow), 0);
    let text = metrics.render_metrics();
    assert!(
        text.contains("kxed_authz_decisions_total{guard=\"admin\",outcome=\"unavailable\"} 1\n"),
        "{text}"
    );
    assert!(
        text.contains("kxed_authz_decisions_total{guard=\"user\",outcome=\"bad_request\"} 2\n"),
        "{text}"
    );

    assert_eq!(
        status(&harness, Method::GET, "/direct", Some(("staff", "alice"))).await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(count("staff", AuthorizationOutcome::Deny), 1);
    assert!(metrics
        .render_metrics()
        .contains("kxed_authz_decisions_total{guard=\"staff\",outcome=\"deny\"} 1\n"));
    harness.shutdown().await.unwrap();
}
