//! `WebauthnPasskeyVerifier` 用真实 ES256 签名走一遍登记与登录，并逐项改坏响应确认会被拒绝。

use super::{TestIdentityHarness, default_test_config, shared_clock_guard, test_keyring};
use crate::auth::user_uuid_for_subject;
use crate::identity::compat::AuditActorStamp;
use crate::identity::error::IdentityError;
use crate::identity::factors::{
    PasskeyFinishLoginInput, PasskeyFinishRegisterInput, PasskeyStartOutput,
    WebauthnPasskeyVerifier,
};
use crate::identity::service::IdentityService;
use crate::identity::types::{IssueSessionOptions, IssuedSession};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use kxed_utils::crypto::sha256_bytes;
use ring::rand::SystemRandom;
use ring::signature::{ECDSA_P256_SHA256_ASN1_SIGNING, EcdsaKeyPair, KeyPair};
use serde_json::{Value, json};
use std::sync::Arc;

const RP_ID: &str = "member.example.test";
const ORIGIN: &str = "https://member.example.test";
const CREDENTIAL_ID: [u8; 16] = [7; 16];
const USER_PRESENT_AND_VERIFIED: u8 = 0x05;
const HAS_ATTESTED_CREDENTIAL: u8 = 0x40;

/// 软件验证器：一把 P-256 私钥加账号的 `userHandle`。
struct Authenticator {
    key: EcdsaKeyPair,
    rng: SystemRandom,
    user_handle: Vec<u8>,
}

impl Authenticator {
    fn new(user_id: i64) -> Self {
        let rng = SystemRandom::new();
        let algorithm = &ECDSA_P256_SHA256_ASN1_SIGNING;
        let pkcs8 = EcdsaKeyPair::generate_pkcs8(algorithm, &rng).unwrap();
        Self {
            key: EcdsaKeyPair::from_pkcs8(algorithm, pkcs8.as_ref(), &rng).unwrap(),
            rng,
            user_handle: user_uuid_for_subject(&user_id.to_string())
                .as_bytes()
                .to_vec(),
        }
    }

    fn register(&self, started: &PasskeyStartOutput) -> Value {
        let mut auth_data =
            authenticator_data(USER_PRESENT_AND_VERIFIED | HAS_ATTESTED_CREDENTIAL, 0);
        auth_data.extend([0; 16]);
        auth_data.extend((CREDENTIAL_ID.len() as u16).to_be_bytes());
        auth_data.extend(CREDENTIAL_ID);
        // COSE EC2 公钥：kty=2、alg=-7、crv=1，后接 x 与 y。
        let point = self.key.public_key().as_ref();
        auth_data.extend([0xa5, 0x01, 0x02, 0x03, 0x26, 0x20, 0x01, 0x21, 0x58, 0x20]);
        auth_data.extend(&point[1..33]);
        auth_data.extend([0x22, 0x58, 0x20]);
        auth_data.extend(&point[33..65]);

        // CBOR：{"fmt": "none", "attStmt": {}, "authData": bytes}
        let mut attestation = vec![0xa3, 0x63];
        attestation.extend(b"fmt");
        attestation.push(0x64);
        attestation.extend(b"none");
        attestation.push(0x67);
        attestation.extend(b"attStmt");
        attestation.extend([0xa0, 0x68]);
        attestation.extend(b"authData");
        attestation.extend([0x58, u8::try_from(auth_data.len()).unwrap()]);
        attestation.extend(auth_data);
        json!({
            "id": encode(&CREDENTIAL_ID),
            "rawId": encode(&CREDENTIAL_ID),
            "type": "public-key",
            "response": {
                "attestationObject": encode(&attestation),
                "clientDataJSON": encode(&client_data("webauthn.create", started, ORIGIN)),
                "transports": ["internal"],
            }
        })
    }

    fn sign_in(&self, started: &PasskeyStartOutput, counter: u32, origin: &str) -> Value {
        let auth_data = authenticator_data(USER_PRESENT_AND_VERIFIED, counter);
        let client_data = client_data("webauthn.get", started, origin);
        let mut signed = auth_data.clone();
        signed.extend(sha256_bytes(&client_data));
        let signature = self.key.sign(&self.rng, &signed).unwrap();
        json!({
            "id": encode(&CREDENTIAL_ID),
            "rawId": encode(&CREDENTIAL_ID),
            "type": "public-key",
            "response": {
                "authenticatorData": encode(&auth_data),
                "clientDataJSON": encode(&client_data),
                "signature": encode(signature.as_ref()),
                "userHandle": encode(&self.user_handle),
            }
        })
    }
}

fn encode(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

fn authenticator_data(flags: u8, counter: u32) -> Vec<u8> {
    let mut data = sha256_bytes(RP_ID.as_bytes()).to_vec();
    data.push(flags);
    data.extend(counter.to_be_bytes());
    data
}

fn client_data(kind: &str, started: &PasskeyStartOutput, origin: &str) -> Vec<u8> {
    json!({
        "type": kind,
        "challenge": started.options["publicKey"]["challenge"],
        "origin": origin,
        "crossOrigin": false,
    })
    .to_string()
    .into_bytes()
}

async fn sign_in(
    service: &IdentityService,
    started: PasskeyStartOutput,
    credential: Value,
) -> Result<IssuedSession, IdentityError> {
    let input = PasskeyFinishLoginInput {
        challenge_id: started.challenge_id,
        credential,
    };
    service
        .finish_passkey_login("member", input, IssueSessionOptions::default())
        .await
}

#[tokio::test]
async fn webauthn_verifier_accepts_only_a_fresh_signature_from_the_registered_key() {
    let _clock = shared_clock_guard().await;
    let h = TestIdentityHarness::memory();
    let (user, _) = h
        .register_email("member", "key@example.com", "Pass#202612", true)
        .await
        .unwrap();
    let service = IdentityService::new(
        h.store.clone(),
        default_test_config(),
        test_keyring(b"kxed-identity-test-primary-key!!"),
    )
    .unwrap()
    .with_passkey_verifier(Arc::new(WebauthnPasskeyVerifier));
    let owner = Authenticator::new(user.id);

    let started = service.start_passkey_register(user.id).await.unwrap();
    let selection = &started.options["publicKey"]["authenticatorSelection"];
    assert_eq!(selection["residentKey"], "required");
    let input = PasskeyFinishRegisterInput {
        credential: owner.register(&started),
        challenge_id: started.challenge_id,
        label: "laptop".to_owned(),
    };
    service
        .finish_passkey_register(user.id, input, &AuditActorStamp::system())
        .await
        .unwrap();

    let start = || service.start_passkey_login("member").unwrap();
    let started = start();
    assert_eq!(
        started.options["publicKey"]["allowCredentials"],
        json!([]),
        "an anonymous start reveals no credential"
    );
    let first = owner.sign_in(&started, 1, ORIGIN);
    let session = sign_in(&service, started, first.clone()).await.unwrap();
    assert_eq!(session.user.id, user.id);

    let started = start();
    let other_key = Authenticator::new(user.id).sign_in(&started, 2, ORIGIN);
    let mut rejected = vec![("another key", started, other_key)];
    rejected.push(("a replayed response", start(), first));
    let started = start();
    let other_origin = owner.sign_in(&started, 2, "https://evil.example.test");
    rejected.push(("another origin", started, other_origin));
    let started = start();
    let mut raised_counter = owner.sign_in(&started, 2, ORIGIN);
    raised_counter["response"]["authenticatorData"] =
        json!(encode(&authenticator_data(USER_PRESENT_AND_VERIFIED, 9)));
    rejected.push(("a raised counter", started, raised_counter));
    let started = start();
    let mut other_user = owner.sign_in(&started, 2, ORIGIN);
    let handle = Authenticator::new(user.id + 1).user_handle;
    other_user["response"]["userHandle"] = json!(encode(&handle));
    rejected.push(("another account", started, other_user));
    let started = start();
    let stale_counter = owner.sign_in(&started, 1, ORIGIN);
    rejected.push(("a counter that did not move", started, stale_counter));
    for (what, started, credential) in rejected {
        let result = sign_in(&service, started, credential).await;
        assert!(
            matches!(result, Err(IdentityError::Unauthenticated(_))),
            "{what} must be rejected"
        );
    }

    let started = start();
    let next = owner.sign_in(&started, 2, ORIGIN);
    assert!(sign_in(&service, started, next).await.is_ok());
}
