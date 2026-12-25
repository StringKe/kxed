use super::tests::{AT, BODY, Billing, configured, deliver_to};
use super::*;
use crate::StatusCode;
use crate::http::HeaderValue;

const SCHEMES: [WebhookScheme; 4] = [
    WebhookScheme::Kxed,
    WebhookScheme::Stripe,
    WebhookScheme::Github,
    WebhookScheme::StandardWebhooks,
];
/// Standard Webhooks 规范示例里的密钥，<https://github.com/standard-webhooks/standard-webhooks/blob/main/spec/standard-webhooks.md>。
const STANDARD_SECRET: &str = "whsec_MfKQ9r8GKYqrTwjUPD8ILPZIo2LaLaSw";

fn headers(pairs: &[(&'static str, &str)]) -> HeaderMap {
    let mut headers = HeaderMap::new();
    for (name, value) in pairs {
        headers.append(*name, HeaderValue::from_str(value).unwrap());
    }
    headers
}

fn secret_for(scheme: WebhookScheme) -> &'static str {
    match scheme {
        WebhookScheme::StandardWebhooks => STANDARD_SECRET,
        _ => "whsec_shared",
    }
}

/// GitHub「Validating webhook deliveries」文档的测试值，<https://docs.github.com/en/webhooks/using-webhooks/validating-webhook-deliveries>。
#[test]
fn github_documented_vector_verifies_without_a_timestamp() {
    let webhook = Webhook::new(WebhookScheme::Github, "It's a Secret to Everybody").unwrap();
    let signature = "sha256=757107ea0eb2509fc211221cce984b8a37570b6d7586c22c46f4379c8b043e17";
    let delivered = headers(&[("x-hub-signature-256", signature)]);
    assert_eq!(
        webhook.verify_at(&delivered, b"Hello, World!", AT),
        Ok(None)
    );
    assert_eq!(
        webhook.verify_at(&delivered, b"Hello, World?", AT),
        Err(SignatureError::Invalid)
    );
    assert_eq!(webhook.sign_at(b"Hello, World!", AT, "unused"), delivered);
}

#[test]
fn standard_webhooks_spec_vector_verifies_under_webhook_and_svix_header_names() {
    let webhook = Webhook::new(WebhookScheme::StandardWebhooks, STANDARD_SECRET).unwrap();
    let body = br#"{"test": 2432232314}"#;
    let (id, timestamp, signature) = (
        "msg_p5jXN8AQM9LWM0D4loKWxJek",
        "1614265330",
        "v1,g0hM9SsE+OTPJTGt/tmIKtSyZlE3uFJELVlNIOLJ1OE=",
    );
    let issued = 1_614_265_330;
    let delivered = headers(&[
        ("webhook-id", id),
        ("webhook-timestamp", timestamp),
        ("webhook-signature", signature),
    ]);
    assert_eq!(
        webhook.verify_at(&delivered, body, issued),
        Ok(Some(issued))
    );
    assert_eq!(webhook.sign_at(body, issued, id), delivered);
    let several = format!("v1a,c2lnbmF0dXJl v1,AAAA {signature}");
    let svix = headers(&[
        ("svix-id", id),
        ("svix-timestamp", timestamp),
        ("svix-signature", several.as_str()),
    ]);
    assert_eq!(webhook.verify_at(&svix, body, issued), Ok(Some(issued)));
    let other_id = headers(&[
        ("webhook-id", "msg_2"),
        ("webhook-timestamp", timestamp),
        ("webhook-signature", signature),
    ]);
    assert_eq!(
        webhook.verify_at(&other_id, body, issued),
        Err(SignatureError::Invalid)
    );
    let late = issued + WEBHOOK_TOLERANCE.as_secs() + 1;
    assert_eq!(
        webhook.verify_at(&delivered, body, late),
        Err(SignatureError::Expired)
    );
    let unprefixed = STANDARD_SECRET.trim_start_matches("whsec_");
    let same_key = Webhook::new(WebhookScheme::StandardWebhooks, unprefixed).unwrap();
    assert_eq!(
        same_key.verify_at(&delivered, body, issued),
        Ok(Some(issued))
    );
}

/// Stripe 文档只给出头的样例（`t=1492774577,v1=5257a8...,v0=6ffbb5...`）与算法，没有公开密钥；
/// 期望值按文档的 `{t}.{body}` 用 `openssl dgst -sha256 -hmac whsec_test_secret` 独立算出。
#[test]
fn stripe_signature_header_follows_the_documented_t_and_v1_layout() {
    let webhook = Webhook::new(WebhookScheme::Stripe, "whsec_test_secret").unwrap();
    let body = br#"{"id":"evt_test_webhook","object":"event"}"#;
    let issued = 1_492_774_577;
    let v1 = "88a022085c6bdb887b02cb26ff76dd681234d9675c0f22844059f55552a8883a";
    let documented_v0 = "6ffbb59b2300aae63f272406069a9788598b792a944a07aba816edb039989a39";
    let header = format!(
        "t={issued},v1={},v1={v1},v0={documented_v0}",
        "0".repeat(64)
    );
    let delivered = headers(&[("stripe-signature", header.as_str())]);
    assert_eq!(
        webhook.verify_at(&delivered, body, issued),
        Ok(Some(issued))
    );
    let exact = format!("t={issued},v1={v1}");
    let exact = headers(&[("stripe-signature", exact.as_str())]);
    assert_eq!(webhook.sign_at(body, issued, "unused"), exact);
    let invalid = Err(SignatureError::Invalid);
    for forged in [
        format!("t={issued},t={issued},v1={v1}"),
        format!("t={},v1={v1}", issued + 1),
        format!("v1={v1}"),
        format!("t={issued},v0={v1}"),
        "t=1492774577,v1=5257a869e7ecebeda32affa62cdca3fa51cad7e77a0e56ff536d0ce8e108d8bd"
            .to_owned(),
    ] {
        assert_eq!(
            webhook.verify_at(
                &headers(&[("stripe-signature", forged.as_str())]),
                body,
                issued
            ),
            invalid,
            "{forged}"
        );
    }
    let late = issued + WEBHOOK_TOLERANCE.as_secs() + 1;
    assert_eq!(
        webhook.verify_at(&delivered, body, late),
        Err(SignatureError::Expired)
    );
}

#[test]
fn every_scheme_verifies_what_it_signs_and_rejects_other_schemes_and_secrets() {
    for scheme in SCHEMES {
        let webhook = Webhook::new(scheme, secret_for(scheme)).unwrap();
        let signed = webhook.sign(BODY);
        assert_eq!(webhook.verify(&signed, BODY), Ok(()), "{scheme}");
        assert_eq!(
            webhook.verify(&signed, b"{}"),
            Err(SignatureError::Invalid),
            "{scheme}"
        );
        let foreign = Webhook::new(scheme, "d2hzZWNfb3RoZXI=").unwrap();
        assert_eq!(
            foreign.verify(&signed, BODY),
            Err(SignatureError::Invalid),
            "{scheme}"
        );
        for other in SCHEMES.into_iter().filter(|other| *other != scheme) {
            let mismatched = Webhook::new(other, secret_for(other)).unwrap();
            assert_eq!(
                mismatched.verify(&signed, BODY),
                Err(SignatureError::Invalid),
                "{scheme} -> {other}"
            );
        }
        assert_eq!(
            Webhook::new(scheme, "").err(),
            Some(WebhookSecretError),
            "{scheme}"
        );
    }
    assert_eq!(
        Webhook::new(WebhookScheme::StandardWebhooks, "whsec_not base64!").unwrap_err(),
        WebhookSecretError
    );
}

#[test]
fn token_header_scheme_compares_the_named_header_and_leaves_the_body_unsigned() {
    let scheme = WebhookScheme::SharedToken {
        header: "x-shared-token",
    };
    let webhook = Webhook::new(scheme, "s3cret-token").unwrap();
    let signed = webhook.sign(BODY);
    assert_eq!(signed.len(), 1);
    assert_eq!(signed["x-shared-token"], "s3cret-token");
    assert_eq!(webhook.verify(&signed, BODY), Ok(()));
    assert_eq!(
        webhook.verify(&headers(&[("x-shared-token", "wrong")]), BODY),
        Err(SignatureError::Invalid)
    );
    assert_eq!(
        webhook.verify(&headers(&[("x-shared-token", "s3cret-token-longer")]), BODY),
        Err(SignatureError::Invalid)
    );
    assert_eq!(
        webhook.verify(&HeaderMap::new(), BODY),
        Err(SignatureError::Invalid)
    );
    let duplicated = headers(&[
        ("x-shared-token", "s3cret-token"),
        ("x-shared-token", "s3cret-token"),
    ]);
    assert_eq!(
        webhook.verify(&duplicated, BODY),
        Err(SignatureError::Invalid)
    );
    assert_eq!(
        Webhook::new(scheme, "").err(),
        Some(WebhookSecretError),
        "an empty token cannot be built"
    );
}

pub(super) struct StripeBilling;
pub(super) struct GithubBilling;
pub(super) struct StandardBilling;

impl WebhookSource for StripeBilling {
    const NAME: &'static str = "billing";
    const SCHEME: WebhookScheme = WebhookScheme::Stripe;
}

impl WebhookSource for GithubBilling {
    const NAME: &'static str = "billing";
    const SCHEME: WebhookScheme = WebhookScheme::Github;
}

impl WebhookSource for StandardBilling {
    const NAME: &'static str = "billing";
    const SCHEME: WebhookScheme = WebhookScheme::StandardWebhooks;
}

/// 配置只给 `secret`，格式取源类型声明的 `SCHEME`；没配 `secret` 的第三方格式在请求时是 500。
async fn declared_scheme_is_used<S: WebhookSource>() {
    let secret = secret_for(S::SCHEME);
    let sender = Webhook::new(S::SCHEME, secret).unwrap();
    let secret_only = configured(&[("webhooks.billing.secret", secret)]);
    assert_eq!(
        deliver_to::<S>(&secret_only, sender.sign(BODY), BODY).await,
        (StatusCode::OK, "invoice.paid".to_owned())
    );
    let kxed = Webhook::new(WebhookScheme::Kxed, secret).unwrap();
    assert_eq!(
        deliver_to::<S>(&secret_only, kxed.sign(BODY), BODY).await,
        (StatusCode::FORBIDDEN, "signature_invalid".to_owned())
    );
    let missing = configured(&[]);
    assert_eq!(
        deliver_to::<S>(&missing, sender.sign(BODY), BODY).await,
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            "webhook_invalid_secret".to_owned()
        )
    );
}

#[tokio::test]
async fn declared_scheme_selects_the_provider_format() {
    declared_scheme_is_used::<StripeBilling>().await;
    declared_scheme_is_used::<GithubBilling>().await;
    declared_scheme_is_used::<StandardBilling>().await;
    let ctx = configured(&[("webhooks.billing.secret", "whsec_shared")]);
    let sender = Webhook::new(WebhookScheme::Stripe, "whsec_shared").unwrap();
    assert_eq!(
        deliver_to::<Billing>(&ctx, sender.sign(BODY), BODY).await,
        (StatusCode::FORBIDDEN, "signature_invalid".to_owned()),
        "a source without SCHEME is kxed"
    );
}
