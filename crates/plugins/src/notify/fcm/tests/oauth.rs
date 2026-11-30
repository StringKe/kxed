use crate::notify::fcm::error::parse_google_rpc_error;
use crate::notify::fcm::oauth::FcmTokenCache;
use crate::notify::fcm::{FcmConfig, FcmError, FcmMessage};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use kxed_core::{CallFailure, FailureClass};
use ring::signature::{KeyPair, UnparsedPublicKey, RSA_PKCS1_2048_8192_SHA256};
use serde_json::{json, Value};

const TEST_RSA_PEM: &str = include_str!("../../../auth/tests/keys/rsa-test-private.pem");

fn service_account_json() -> String {
    json!({
        "type": "service_account",
        "project_id": "kxed-demo-123",
        "private_key_id": "key-1",
        "private_key": TEST_RSA_PEM,
        "client_email": "fcm-sender@kxed-demo-123.iam.gserviceaccount.com",
        "client_id": "1234567890",
        "token_uri": "https://oauth2.googleapis.com/token"
    })
    .to_string()
}

#[test]
fn service_account_json_parses_and_signs_verifiable_rs256_jwt() {
    let config = FcmConfig::from_service_account_json(&service_account_json()).unwrap();
    assert_eq!(config.project_id, "kxed-demo-123");
    assert_eq!(
        config.send_url(),
        "https://fcm.googleapis.com/v1/projects/kxed-demo-123/messages:send"
    );

    let key_pair = config.parse_key_pair().unwrap();
    let public_der = key_pair.public_key().as_ref().to_vec();
    let cache = FcmTokenCache::new(config.client_email, config.token_uri, key_pair);

    let jwt = cache.sign_assertion(1_700_000_000).unwrap();
    let parts: Vec<&str> = jwt.split('.').collect();
    assert_eq!(parts.len(), 3);

    let header: Value = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(parts[0]).unwrap()).unwrap();
    assert_eq!(header["alg"], "RS256");
    assert_eq!(header["typ"], "JWT");

    let claims: Value = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(parts[1]).unwrap()).unwrap();
    assert_eq!(
        claims["iss"],
        "fcm-sender@kxed-demo-123.iam.gserviceaccount.com"
    );
    assert_eq!(
        claims["scope"],
        "https://www.googleapis.com/auth/firebase.messaging"
    );
    assert_eq!(claims["aud"], "https://oauth2.googleapis.com/token");
    assert_eq!(claims["iat"], 1_700_000_000);
    assert_eq!(claims["exp"], 1_700_003_600);

    let signature = URL_SAFE_NO_PAD.decode(parts[2]).unwrap();
    UnparsedPublicKey::new(&RSA_PKCS1_2048_8192_SHA256, &public_der)
        .verify(format!("{}.{}", parts[0], parts[1]).as_bytes(), &signature)
        .expect("RS256 service account JWT must verify");
}

#[test]
fn fcm_rpc_error_parser_and_error_codes_match_contract() {
    let body = json!({
        "error": {
            "code": 404,
            "message": "Requested entity was not found.",
            "status": "NOT_FOUND",
            "details": [
                { "@type": "type.googleapis.com/google.rpc.DebugInfo", "detail": "ignored" },
                { "@type": "type.googleapis.com/google.firebase.fcm.v1.FcmError", "errorCode": "UNREGISTERED" }
            ]
        }
    });
    let parsed = parse_google_rpc_error(&serde_json::to_vec(&body).unwrap());
    assert_eq!(parsed.fcm_error_code.as_deref(), Some("UNREGISTERED"));
    assert_eq!(parsed.status.as_deref(), Some("NOT_FOUND"));
    assert_eq!(
        parsed.message.as_deref(),
        Some("Requested entity was not found.")
    );

    let wire = FcmMessage::new("dev-token-1")
        .title("Hi")
        .body("World")
        .data_entry("order_id", "42")
        .android(json!({ "priority": "HIGH" }))
        .to_wire_body()
        .unwrap();
    assert_eq!(wire["message"]["token"], "dev-token-1");
    assert_eq!(wire["message"]["notification"]["title"], "Hi");
    assert_eq!(wire["message"]["data"]["order_id"], "42");
    assert_eq!(wire["message"]["android"]["priority"], "HIGH");

    let denied = FcmError::Denied {
        reason: "bad cert".to_owned(),
    };
    assert_eq!(denied.code(), "notify_fcm_denied");
    assert_eq!(denied.class(), FailureClass::Settled);

    let rejected = FcmError::Rejected {
        status: 400,
        error_code: Some("INVALID_ARGUMENT".to_owned()),
        reason: "bad field".to_owned(),
    };
    assert_eq!(rejected.code(), "notify_fcm_rejected");
    assert_eq!(rejected.class(), FailureClass::Settled);

    let rate_limited = FcmError::RateLimited {
        reason: "quota".to_owned(),
    };
    assert_eq!(rate_limited.code(), "notify_fcm_rate_limited");
    assert_eq!(rate_limited.class(), FailureClass::NotExecuted);

    let bad_cfg = FcmConfig::from_service_account_json("not json").unwrap_err();
    assert_eq!(bad_cfg.code(), "notify_invalid_config");
}
