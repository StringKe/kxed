use super::*;
use crate::crypto::{AppCtxCrypto, MIN_APP_KEY_BYTES};
use crate::plugin::AppState;
use crate::{AppErrCode, ConfigLoader, ConfigRepository, RequestContext, StatusCode};
use axum::body::Body;
use axum::http::Request;
use axum::routing::post;
use axum::Router;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use std::fs;
use tower::ServiceExt;

const AT: u64 = 1_800_000_000;
const BODY: &[u8] = br#"{"id":"evt_1","type":"invoice.paid"}"#;

struct Billing;

impl WebhookSource for Billing {
    const NAME: &'static str = "billing";
}

fn app_key(byte: u8) -> String {
    STANDARD.encode([byte; MIN_APP_KEY_BYTES])
}

fn context(repository: ConfigRepository) -> AppCtx {
    let state = AppState::default();
    state.insert("test", repository).unwrap();
    AppCtx::new(state)
}

fn configured(overrides: &[(&str, &str)]) -> AppCtx {
    let mut loader = ConfigLoader::testing();
    for (path, value) in overrides {
        loader = loader.with_override(path, *value).unwrap();
    }
    context(loader.load().unwrap())
}

fn header(headers: &HeaderMap, name: &str) -> String {
    headers[name].to_str().unwrap().to_owned()
}

#[test]
fn signature_is_hmac_sha256_over_timestamp_dot_body_in_two_headers() {
    let headers = Webhook::new("shared secret").sign_at(BODY, AT);
    let expected = Hmac::<Sha256>::new_from_slice(b"shared secret")
        .unwrap()
        .chain_update(format!("{AT}.").as_bytes())
        .chain_update(BODY)
        .finalize()
        .into_bytes();
    assert_eq!(
        header(&headers, "webhook-signature"),
        format!("sha256={}", const_hex::encode(expected))
    );
    assert_eq!(header(&headers, "webhook-timestamp"), AT.to_string());
    assert_eq!(headers.len(), 2);
}

#[test]
fn verify_rejects_tampered_body_timestamp_foreign_secret_and_malformed_headers() {
    let webhook = Webhook::new("shared secret");
    let headers = webhook.sign_at(BODY, AT);
    assert_eq!(webhook.verify_at(&headers, BODY, AT), Ok(()));
    let invalid = Err(SignatureError::Invalid);
    assert_eq!(webhook.verify_at(&headers, b"{}", AT), invalid);
    assert_eq!(Webhook::new("other").verify_at(&headers, BODY, AT), invalid);
    let mut shifted = headers.clone();
    shifted.insert("webhook-timestamp", HeaderValue::from(AT + 1));
    assert_eq!(webhook.verify_at(&shifted, BODY, AT), invalid);
    for missing in ["webhook-signature", "webhook-timestamp"] {
        let mut partial = headers.clone();
        partial.remove(missing);
        assert_eq!(webhook.verify_at(&partial, BODY, AT), invalid, "{missing}");
    }
    let signature = header(&headers, "webhook-signature");
    for malformed in [
        signature.trim_start_matches("sha256=").to_owned(),
        signature.replace("sha256=", "sha1="),
        format!("{signature}00"),
        signature[..signature.len() - 2].to_owned(),
    ] {
        let mut changed = headers.clone();
        changed.insert("webhook-signature", malformed.parse().unwrap());
        assert_eq!(
            webhook.verify_at(&changed, BODY, AT),
            invalid,
            "{malformed}"
        );
    }
    let mut doubled = headers.clone();
    doubled.append("webhook-signature", signature.parse().unwrap());
    assert_eq!(webhook.verify_at(&doubled, BODY, AT), invalid);
}

#[test]
fn timestamps_outside_the_tolerance_on_either_side_are_expired() {
    let webhook = Webhook::new("shared secret");
    let headers = webhook.sign_at(BODY, AT);
    let tolerance = WEBHOOK_TOLERANCE.as_secs();
    for now in [AT - tolerance, AT + tolerance] {
        assert_eq!(webhook.verify_at(&headers, BODY, now), Ok(()), "{now}");
    }
    for now in [AT - tolerance - 1, AT + tolerance + 1] {
        assert_eq!(
            webhook.verify_at(&headers, BODY, now),
            Err(SignatureError::Expired),
            "{now}"
        );
    }
    let fresh = webhook.sign(BODY);
    assert_eq!(webhook.verify(&fresh, BODY), Ok(()));
}

#[test]
fn configured_secret_and_header_names_replace_the_defaults() {
    let ctx = configured(&[
        ("app.key", app_key(1).as_str()),
        ("webhooks.billing.secret", "whsec_shared"),
        ("webhooks.billing.signature_header", "X-Billing-Signature"),
        ("webhooks.billing.timestamp_header", "X-Billing-Timestamp"),
    ]);
    let webhook = ctx.webhook::<Billing>().unwrap();
    let headers = webhook.sign_at(BODY, AT);
    assert!(headers.contains_key("x-billing-signature"));
    assert!(headers.contains_key("x-billing-timestamp"));
    assert_eq!(
        header(&headers, "x-billing-signature"),
        header(
            &Webhook::new("whsec_shared").sign_at(BODY, AT),
            "webhook-signature"
        )
    );
    let derived = configured(&[("app.key", app_key(1).as_str())]);
    let derived_headers = derived.webhook::<Billing>().unwrap().sign_at(BODY, AT);
    assert_ne!(
        header(&derived_headers, "webhook-signature"),
        header(&headers, "x-billing-signature")
    );
}

#[test]
fn derived_secrets_follow_app_key_rotation_and_fail_closed_without_any_key() {
    let old = configured(&[("app.key", app_key(1).as_str())]);
    let issued = old.webhook::<Billing>().unwrap().sign_at(BODY, AT);
    let other = configured(&[("app.key", app_key(2).as_str())]);
    let rejected = other.webhook::<Billing>().unwrap();
    assert_eq!(
        rejected.verify_at(&issued, BODY, AT),
        Err(SignatureError::Invalid)
    );
    let mut loader = ConfigLoader::testing()
        .with_override("app.key", app_key(2))
        .unwrap();
    loader = loader
        .with_override("app.previous_keys", vec![app_key(1)])
        .unwrap();
    let rotated = context(loader.load().unwrap())
        .webhook::<Billing>()
        .unwrap();
    assert_eq!(rotated.verify_at(&issued, BODY, AT), Ok(()));
    let error = configured(&[]).webhook::<Billing>().unwrap_err();
    assert_eq!(error.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(error.code(), Some("app_key_missing"));
    let empty = configured(&[("webhooks.billing.secret", "")]);
    assert_eq!(
        empty.webhook::<Billing>().unwrap_err().code(),
        Some("app_key_missing")
    );
}

#[test]
fn invalid_header_names_fail_the_same_way_in_preflight_and_at_use_without_echoing_secrets() {
    let check = crate::section_checks()
        .into_iter()
        .find(|check| check.namespace == "webhooks")
        .unwrap();
    assert!(check.owners.is_empty());
    for (path, value) in [
        ("webhooks.billing.signature_header", "bad header"),
        ("webhooks.billing.timestamp_header", "webhook-signature"),
    ] {
        let repository = ConfigLoader::testing()
            .with_override("webhooks.billing.secret", "whsec_do_not_echo")
            .unwrap()
            .with_override(path, value)
            .unwrap()
            .load()
            .unwrap();
        let direct = repository.config::<WebhooksConfig>().err().expect(path);
        let preflight = (check.check)(&repository).unwrap_err();
        assert_eq!(direct.to_string(), preflight.to_string());
        assert!(
            !direct.to_string().contains("whsec_do_not_echo"),
            "{direct}"
        );
        let error = context(repository).webhook::<Billing>().unwrap_err();
        assert_eq!(error.status(), StatusCode::INTERNAL_SERVER_ERROR);
    }
}

#[test]
fn environment_secret_overrides_the_config_file() {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir(root.path().join("config")).unwrap();
    fs::write(
        root.path().join("config/webhooks.toml"),
        "[billing]\nsecret = \"from-file\"\n",
    )
    .unwrap();
    fs::write(
        root.path().join(".env"),
        "KXED__WEBHOOKS__BILLING__SECRET=from-env\n",
    )
    .unwrap();
    let repository = ConfigLoader::testing()
        .root(root.path())
        .read_files(true)
        .read_dotenv(true)
        .load()
        .unwrap();
    let webhook = context(repository).webhook::<Billing>().unwrap();
    let issued = Webhook::new("from-env").sign_at(BODY, AT);
    assert_eq!(webhook.verify_at(&issued, BODY, AT), Ok(()));
}

async fn receive(hook: VerifiedWebhook<Billing>) -> Result<String, AppErr> {
    let event: serde_json::Value = hook.json()?;
    Ok(event["type"].as_str().unwrap_or_default().to_owned())
}

async fn deliver(ctx: &AppCtx, headers: HeaderMap, body: &'static [u8]) -> (StatusCode, String) {
    let mut request = Request::post("/hooks/billing")
        .body(Body::from(body))
        .unwrap();
    request.headers_mut().extend(headers);
    request
        .extensions_mut()
        .insert(RequestContext::new("request", ctx.app_state()));
    let routes = Router::new().route("/hooks/billing", post(receive));
    let response = routes.oneshot(request).await.unwrap();
    let status = response.status();
    let code = response
        .extensions()
        .get::<AppErrCode>()
        .map(|code| code.as_str().to_owned());
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let text = String::from_utf8(body.to_vec()).unwrap();
    (status, code.unwrap_or(text))
}

#[tokio::test]
async fn verified_webhook_extractor_admits_signed_bodies_and_rejects_the_rest() {
    let ctx = configured(&[("webhooks.billing.secret", "whsec_shared")]);
    let sender = Webhook::new("whsec_shared");
    assert_eq!(
        deliver(&ctx, sender.sign(BODY), BODY).await,
        (StatusCode::OK, "invoice.paid".to_owned())
    );
    let rejected = (StatusCode::FORBIDDEN, "invalid_signature".to_owned());
    let tampered: &[u8] = br#"{"id":"evt_1","type":"invoice.void"}"#;
    assert_eq!(deliver(&ctx, sender.sign(BODY), tampered).await, rejected);
    assert_eq!(deliver(&ctx, HeaderMap::new(), BODY).await, rejected);
    let stale = sender.sign_at(BODY, unix_now() - WEBHOOK_TOLERANCE.as_secs() - 60);
    assert_eq!(deliver(&ctx, stale, BODY).await, rejected);
    let not_json: &[u8] = b"not json";
    assert_eq!(
        deliver(&ctx, sender.sign(not_json), not_json).await,
        (StatusCode::BAD_REQUEST, "invalid_json".to_owned())
    );
}
