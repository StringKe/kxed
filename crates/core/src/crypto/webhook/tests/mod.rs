use super::scheme_tests::StripeBilling;
use super::*;
use crate::crypto::{AppCtxCrypto, MIN_APP_KEY_BYTES};
use crate::plugin::AppState;
use crate::{AppErrCode, ConfigLoader, ConfigRepository, RequestContext, StatusCode};
use axum::body::Body;
use axum::http::{HeaderValue, Request};
use axum::routing::post;
use axum::Router;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use std::fs;
use tower::ServiceExt;

mod replay;

pub(super) const AT: u64 = 1_800_000_000;
pub(super) const BODY: &[u8] = br#"{"id":"evt_1","type":"invoice.paid"}"#;
const ID: &str = "msg_1";

pub(super) struct Billing;

impl WebhookSource for Billing {
    const NAME: &'static str = "billing";
}

fn kxed(secret: &str) -> Webhook {
    Webhook::new(WebhookScheme::Kxed, secret).unwrap()
}

fn app_key(byte: u8) -> String {
    let bytes: [u8; MIN_APP_KEY_BYTES] =
        std::array::from_fn(|i| byte.wrapping_add((i as u8).wrapping_mul(37)) ^ (i as u8));
    STANDARD.encode(bytes)
}

fn context(repository: ConfigRepository) -> AppCtx {
    let state = AppState::default();
    state.insert("test", repository).unwrap();
    AppCtx::new(state)
}

pub(super) fn configured(overrides: &[(&str, &str)]) -> AppCtx {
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
fn kxed_signature_is_hmac_sha256_over_timestamp_dot_body_in_two_headers() {
    let headers = kxed("shared secret").sign_at(BODY, AT, ID);
    let expected = Hmac::<Sha256>::new_from_slice(b"shared secret")
        .unwrap()
        .chain_update(format!("{AT}.").as_bytes())
        .chain_update(BODY)
        .finalize()
        .into_bytes();
    assert_eq!(
        header(&headers, "kxed-signature"),
        format!("sha256={}", const_hex::encode(expected))
    );
    assert_eq!(header(&headers, "kxed-timestamp"), AT.to_string());
    assert_eq!(headers.len(), 2);
}

#[test]
fn verify_rejects_tampered_body_timestamp_foreign_secret_and_malformed_headers() {
    let webhook = kxed("shared secret");
    let headers = webhook.sign_at(BODY, AT, ID);
    assert_eq!(webhook.verify_at(&headers, BODY, AT), Ok(Some(AT)));
    let invalid = Err(SignatureError::Invalid);
    assert_eq!(webhook.verify_at(&headers, b"{}", AT), invalid);
    assert_eq!(kxed("other").verify_at(&headers, BODY, AT), invalid);
    let mut shifted = headers.clone();
    shifted.insert("kxed-timestamp", HeaderValue::from(AT + 1));
    assert_eq!(webhook.verify_at(&shifted, BODY, AT), invalid);
    for missing in ["kxed-signature", "kxed-timestamp"] {
        let mut partial = headers.clone();
        partial.remove(missing);
        assert_eq!(webhook.verify_at(&partial, BODY, AT), invalid, "{missing}");
    }
    let signature = header(&headers, "kxed-signature");
    for malformed in [
        signature.trim_start_matches("sha256=").to_owned(),
        signature.replace("sha256=", "sha1="),
        format!("{signature}00"),
        signature[..signature.len() - 2].to_owned(),
    ] {
        let mut changed = headers.clone();
        changed.insert("kxed-signature", malformed.parse().unwrap());
        assert_eq!(
            webhook.verify_at(&changed, BODY, AT),
            invalid,
            "{malformed}"
        );
    }
    let mut doubled = headers.clone();
    doubled.append("kxed-signature", signature.parse().unwrap());
    assert_eq!(webhook.verify_at(&doubled, BODY, AT), invalid);
}

#[test]
fn timestamps_outside_the_tolerance_on_either_side_are_expired() {
    let webhook = kxed("shared secret");
    let headers = webhook.sign_at(BODY, AT, ID);
    let tolerance = WEBHOOK_TOLERANCE.as_secs();
    for now in [AT - tolerance, AT + tolerance] {
        assert_eq!(
            webhook.verify_at(&headers, BODY, now),
            Ok(Some(AT)),
            "{now}"
        );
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
fn configured_secret_replaces_the_derived_key_and_previous_secrets_still_verify() {
    let ctx = configured(&[
        ("app.key", app_key(1).as_str()),
        ("webhooks.billing.secret", "whsec_new"),
    ]);
    let webhook = ctx.webhook::<Billing>().unwrap();
    assert_eq!(webhook.scheme(), WebhookScheme::Kxed);
    let issued = webhook.sign_at(BODY, AT, ID);
    assert_eq!(
        header(&issued, "kxed-signature"),
        header(&kxed("whsec_new").sign_at(BODY, AT, ID), "kxed-signature")
    );
    let derived = configured(&[("app.key", app_key(1).as_str())]);
    let derived_headers = derived.webhook::<Billing>().unwrap().sign_at(BODY, AT, ID);
    assert_ne!(
        header(&derived_headers, "kxed-signature"),
        header(&issued, "kxed-signature")
    );
    let rotated = context(
        ConfigLoader::testing()
            .with_override("webhooks.billing.secret", "whsec_next")
            .unwrap()
            .with_override("webhooks.billing.previous_secrets", vec!["whsec_new"])
            .unwrap()
            .load()
            .unwrap(),
    )
    .webhook::<Billing>()
    .unwrap();
    assert_eq!(rotated.verify_at(&issued, BODY, AT), Ok(Some(AT)));
    let signed_by_rotated = rotated.sign_at(BODY, AT, ID);
    assert_eq!(
        kxed("whsec_next").verify_at(&signed_by_rotated, BODY, AT),
        Ok(Some(AT))
    );
}

#[test]
fn derived_secrets_follow_app_key_rotation_and_fail_closed_without_any_key() {
    let old = configured(&[("app.key", app_key(1).as_str())]);
    let issued = old.webhook::<Billing>().unwrap().sign_at(BODY, AT, ID);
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
    assert_eq!(rotated.verify_at(&issued, BODY, AT), Ok(Some(AT)));
    let error = configured(&[]).webhook::<Billing>().unwrap_err();
    assert_eq!(error.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(error.code(), Some("app_key_missing"));
    assert_eq!(
        (
            crate::CallFailure::class(&error),
            crate::CallFailure::may_have_executed(&error)
        ),
        (crate::FailureClass::Settled, false)
    );
    let empty = configured(&[("webhooks.billing.secret", "")]);
    assert_eq!(
        empty.webhook::<Billing>().unwrap_err().code(),
        Some("app_key_missing")
    );
}

#[test]
fn bad_source_config_fails_the_same_way_in_preflight_and_at_use_without_echoing_secrets() {
    let check = crate::section_checks()
        .into_iter()
        .find(|check| check.namespace == "webhooks")
        .unwrap();
    assert!(check.owners.is_empty());
    let secret = |loader: ConfigLoader, value: &str| {
        loader
            .with_override("webhooks.billing.secret", value)
            .unwrap()
    };
    let loaders = [
        secret(
            ConfigLoader::testing()
                .with_override("webhooks.billing.scheme", "stripe")
                .unwrap(),
            "whsec_do_not_echo",
        ),
        secret(
            ConfigLoader::testing()
                .with_override("webhooks.billing.signature_header", "X-Billing-Signature")
                .unwrap(),
            "whsec_do_not_echo",
        ),
        ConfigLoader::testing()
            .with_override(
                "webhooks.billing.previous_secrets",
                vec!["whsec_do_not_echo"],
            )
            .unwrap(),
    ];
    for loader in loaders {
        let repository = loader.load().unwrap();
        let direct = repository
            .config::<WebhooksConfig>()
            .err()
            .expect("rejected");
        let preflight = (check.check)(&repository).unwrap_err();
        assert_eq!(direct.to_string(), preflight.to_string());
        assert!(!direct.to_string().contains("do_not_echo"), "{direct}");
        let command = AppErr::from(Webhook::configured::<Billing>(&repository).unwrap_err());
        assert_eq!(
            command.command_exit(),
            Some(crate::command::CommandExit::Config)
        );
        assert_eq!(
            (
                crate::CallFailure::class(&command),
                crate::CallFailure::may_have_executed(&command)
            ),
            (crate::FailureClass::Settled, false)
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
    let webhook = context(repository).webhook::<StripeBilling>().unwrap();
    assert_eq!(webhook.scheme(), WebhookScheme::Stripe);
    let issued = Webhook::new(WebhookScheme::Stripe, "from-env")
        .unwrap()
        .sign_at(BODY, AT, ID);
    assert_eq!(webhook.verify_at(&issued, BODY, AT), Ok(Some(AT)));
}

async fn receive<S: WebhookSource>(hook: VerifiedWebhook<S>) -> Result<String, AppErr> {
    let event: serde_json::Value = hook.json()?;
    Ok(event["type"].as_str().unwrap_or_default().to_owned())
}

async fn deliver(ctx: &AppCtx, headers: HeaderMap, body: &'static [u8]) -> (StatusCode, String) {
    deliver_to::<Billing>(ctx, headers, body).await
}

pub(super) async fn deliver_to<S: WebhookSource>(
    ctx: &AppCtx,
    headers: HeaderMap,
    body: &'static [u8],
) -> (StatusCode, String) {
    let mut request = Request::post("/hooks/billing")
        .body(Body::from(body))
        .unwrap();
    request.headers_mut().extend(headers);
    request
        .extensions_mut()
        .insert(RequestContext::new("request", ctx.app_state()));
    let routes = Router::new().route("/hooks/billing", post(receive::<S>));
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
    let sender = kxed("whsec_shared");
    assert_eq!(
        deliver(&ctx, sender.sign(BODY), BODY).await,
        (StatusCode::OK, "invoice.paid".to_owned())
    );
    let rejected = (StatusCode::FORBIDDEN, "signature_invalid".to_owned());
    let tampered: &[u8] = br#"{"id":"evt_1","type":"invoice.void"}"#;
    assert_eq!(deliver(&ctx, sender.sign(BODY), tampered).await, rejected);
    assert_eq!(deliver(&ctx, HeaderMap::new(), BODY).await, rejected);
    let stale = sender.sign_at(BODY, unix_now() - WEBHOOK_TOLERANCE.as_secs() - 60, ID);
    assert_eq!(deliver(&ctx, stale, BODY).await, rejected);
    let not_json: &[u8] = b"not json";
    assert_eq!(
        deliver(&ctx, sender.sign(not_json), not_json).await,
        (StatusCode::BAD_REQUEST, "invalid_json".to_owned())
    );
}
