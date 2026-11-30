use crate::auth::jwt::crypto::jsonwebtoken::{encode, Algorithm, EncodingKey, Header};
use crate::auth::oauth::OAuthProviderConfig;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use ring::rand::SystemRandom;
use ring::signature::{self, EcdsaKeyPair, KeyPair};
use serde_json::{json, Value};
use std::time::UNIX_EPOCH;

pub(super) const TEST_ISSUER: &str = "https://idp.example.com";
pub(super) const TEST_JWKS_URI: &str = "https://idp.example.com/.well-known/jwks.json";
pub(super) const TEST_CLIENT_ID: &str = "app-client-42";

pub(super) struct EcTestKey {
    pub(super) kid: String,
    pub(super) signing: EncodingKey,
    pub(super) jwk: Value,
}

impl EcTestKey {
    pub(super) fn generate(kid: &str) -> Self {
        let rng = SystemRandom::new();
        let pkcs8 = EcdsaKeyPair::generate_pkcs8(&signature::ECDSA_P256_SHA256_FIXED_SIGNING, &rng)
            .unwrap();
        let pair = EcdsaKeyPair::from_pkcs8(
            &signature::ECDSA_P256_SHA256_FIXED_SIGNING,
            pkcs8.as_ref(),
            &rng,
        )
        .unwrap();
        let uncompressed = pair.public_key().as_ref();
        assert_eq!(uncompressed.len(), 65);
        assert_eq!(uncompressed[0], 0x04);
        let x = URL_SAFE_NO_PAD.encode(&uncompressed[1..33]);
        let y = URL_SAFE_NO_PAD.encode(&uncompressed[33..65]);
        Self {
            kid: kid.to_owned(),
            signing: EncodingKey::from_ec_der(pkcs8.as_ref()),
            jwk: json!({
                "kty": "EC",
                "crv": "P-256",
                "use": "sig",
                "alg": "ES256",
                "kid": kid,
                "x": x,
                "y": y,
            }),
        }
    }

    pub(super) fn sign(&self, claims: &Value) -> String {
        let mut header = Header::new(Algorithm::ES256);
        header.kid = Some(self.kid.clone());
        encode(&header, claims, &self.signing).unwrap()
    }
}

pub(super) fn now_unix() -> i64 {
    kxed_core::clock::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

pub(super) fn oidc_provider_with_jwks() -> OAuthProviderConfig {
    OAuthProviderConfig::oidc("custom", TEST_ISSUER, TEST_CLIENT_ID, None, None)
        .with_jwks_uri(TEST_JWKS_URI)
}
