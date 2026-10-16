use super::super::scheme_tests::{GithubBilling, StandardBilling, StripeBilling};
use super::super::*;
use super::{configured, BODY};
use crate::{RequestContext, StatusCode};
use axum::body::Body;
use axum::http::{HeaderValue, Request};
use axum::routing::post;
use axum::Router;
use tower::ServiceExt;

async fn keyed<S: WebhookSource>(hook: VerifiedWebhook<S>) -> String {
    format!("{} {}", hook.replay_key(), hook.replay_window().as_secs())
}

async fn replay_key<S: WebhookSource>(
    ctx: &AppCtx,
    headers: HeaderMap,
    body: &'static [u8],
) -> (String, u64) {
    let mut request = Request::post("/hooks").body(Body::from(body)).unwrap();
    request.headers_mut().extend(headers);
    request
        .extensions_mut()
        .insert(RequestContext::new("request", ctx.app_state()));
    let response = Router::new()
        .route("/hooks", post(keyed::<S>))
        .oneshot(request)
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let text = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let text = String::from_utf8(text.to_vec()).unwrap();
    let (key, window) = text.split_once(' ').unwrap();
    (key.to_owned(), window.parse().unwrap())
}

fn source(secret: &str) -> AppCtx {
    configured(&[("webhooks.billing.secret", secret)])
}

#[tokio::test]
async fn github_replay_key_ignores_the_unsigned_delivery_header() {
    let ctx = source("github secret");
    let sender = Webhook::new(WebhookScheme::Github, "github secret").unwrap();
    let mut first = sender.sign(BODY);
    first.insert("x-github-delivery", HeaderValue::from_static("guid-1"));
    let mut renamed = sender.sign(BODY);
    renamed.insert("x-github-delivery", HeaderValue::from_static("guid-2"));
    let (key, window) = replay_key::<GithubBilling>(&ctx, first, BODY).await;
    assert!(key.starts_with("webhook:billing:"), "{key}");
    assert_eq!(window, UNTIMED_REPLAY_RETENTION.as_secs());
    assert_eq!(
        replay_key::<GithubBilling>(&ctx, renamed, BODY).await.0,
        key
    );
    let other: &[u8] = br#"{"id":"evt_2","type":"invoice.paid"}"#;
    assert_ne!(
        replay_key::<GithubBilling>(&ctx, sender.sign(other), other)
            .await
            .0,
        key
    );
}

#[tokio::test]
async fn timed_replay_key_repeats_for_a_replayed_delivery_and_changes_when_resigned() {
    let ctx = source("whsec_shared");
    let sender = Webhook::new(WebhookScheme::Stripe, "whsec_shared").unwrap();
    let now = unix_now();
    let delivered = sender.sign_at(BODY, now, "unused");
    let (key, window) = replay_key::<StripeBilling>(&ctx, delivered.clone(), BODY).await;
    assert_eq!(window, WEBHOOK_TOLERANCE.as_secs() * 2);
    assert_eq!(
        replay_key::<StripeBilling>(&ctx, delivered, BODY).await.0,
        key
    );
    let resigned = sender.sign_at(BODY, now - 1, "unused");
    assert_ne!(
        replay_key::<StripeBilling>(&ctx, resigned, BODY).await.0,
        key
    );
}

#[tokio::test]
async fn standard_webhooks_replay_key_follows_the_signed_message_id() {
    let secret = "whsec_MfKQ9r8GKYqrTwjUPD8ILPZIo2LaLaSw";
    let ctx = source(secret);
    let sender = Webhook::new(WebhookScheme::StandardWebhooks, secret).unwrap();
    let now = unix_now();
    let key = async |headers: HeaderMap| replay_key::<StandardBilling>(&ctx, headers, BODY).await.0;
    let first = key(sender.sign_at(BODY, now, "msg_1")).await;
    let retried = key(sender.sign_at(BODY, now - 1, "msg_1")).await;
    let other = key(sender.sign_at(BODY, now, "msg_2")).await;
    assert_eq!(first, retried, "a retry keeps the signed message id");
    assert_ne!(first, other);
}

#[test]
fn an_invalid_secret_converts_to_a_500_without_echoing_it() {
    fn build(secret: &str) -> Result<Webhook, AppErr> {
        Ok(Webhook::new(WebhookScheme::StandardWebhooks, secret)?)
    }
    let error = build("whsec_do_not_echo!").unwrap_err();
    assert_eq!(error.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(error.code(), Some("webhook_invalid_secret"));
    assert!(!format!("{error:?}").contains("do_not_echo"));
}
