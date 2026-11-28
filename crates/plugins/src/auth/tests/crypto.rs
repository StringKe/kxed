//! ring 后端对每个 JWT 算法族签名、验签，并拒绝改动过的签名与错配的密钥族。

use crate::auth::jsonwebtoken::{
    decode, encode, get_current_timestamp, Algorithm, DecodingKey, EncodingKey, Header, Validation,
};
use ring::rand::SystemRandom;
use ring::signature::{self, EcdsaKeyPair, Ed25519KeyPair, KeyPair};
use serde_json::{json, Value};

const RSA_PRIVATE: &[u8] = include_bytes!("keys/rsa-test-private.pem");
const RSA_PUBLIC: &[u8] = include_bytes!("keys/rsa-test-public.pem");

fn round_trip(algorithm: Algorithm, signing: &EncodingKey, verifying: &DecodingKey) {
    let claims = json!({"sub": "1001", "exp": get_current_timestamp() + 600});
    let token = encode(&Header::new(algorithm), &claims, signing).unwrap();
    let mut validation = Validation::new(algorithm);
    validation.validate_aud = false;
    let decoded = decode::<Value>(&token, verifying, &validation).unwrap();
    assert_eq!(decoded.claims["sub"], "1001", "{algorithm:?}");
    let (body, signature) = token.rsplit_once('.').unwrap();
    let flipped = if signature.starts_with('A') { "B" } else { "A" };
    let tampered = format!("{body}.{flipped}{}", &signature[1..]);
    assert!(
        decode::<Value>(&tampered, verifying, &validation).is_err(),
        "{algorithm:?}"
    );
}

fn ec_keys(signing: &'static signature::EcdsaSigningAlgorithm) -> (EncodingKey, DecodingKey) {
    let random = SystemRandom::new();
    let pkcs8 = EcdsaKeyPair::generate_pkcs8(signing, &random).unwrap();
    let pair = EcdsaKeyPair::from_pkcs8(signing, pkcs8.as_ref(), &random).unwrap();
    let point = pair.public_key().as_ref().to_vec();
    (
        EncodingKey::from_ec_der(pkcs8.as_ref()),
        DecodingKey::from_ec_der(&point),
    )
}

#[test]
fn every_algorithm_family_signs_and_verifies_on_ring() {
    for algorithm in [Algorithm::HS256, Algorithm::HS384, Algorithm::HS512] {
        let key = [7_u8; 64];
        round_trip(
            algorithm,
            &EncodingKey::from_secret(&key).unwrap(),
            &DecodingKey::from_secret(&key).unwrap(),
        );
    }
    let private = EncodingKey::from_rsa_pem(RSA_PRIVATE).unwrap();
    let public = DecodingKey::from_rsa_pem(RSA_PUBLIC).unwrap();
    for algorithm in [
        Algorithm::RS256,
        Algorithm::RS384,
        Algorithm::RS512,
        Algorithm::PS256,
        Algorithm::PS384,
        Algorithm::PS512,
    ] {
        round_trip(algorithm, &private, &public);
    }
    let (signing, verifying) = ec_keys(&signature::ECDSA_P256_SHA256_FIXED_SIGNING);
    round_trip(Algorithm::ES256, &signing, &verifying);
    let (signing, verifying) = ec_keys(&signature::ECDSA_P384_SHA384_FIXED_SIGNING);
    round_trip(Algorithm::ES384, &signing, &verifying);
    let pkcs8 = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
    let pair = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap();
    let public = DecodingKey::from_ed_der(pair.public_key().as_ref());
    round_trip(
        Algorithm::EdDSA,
        &EncodingKey::from_ed_der(pkcs8.as_ref()),
        &public,
    );
}

#[test]
fn empty_hmac_keys_are_rejected_before_signing_or_verifying() {
    assert!(EncodingKey::from_secret(b"").is_err());
    assert!(DecodingKey::from_secret(b"").is_err());
    assert!(EncodingKey::from_base64_secret("").is_err());
    assert!(DecodingKey::from_base64_secret("").is_err());
}

#[test]
fn a_key_of_another_family_is_rejected() {
    let claims = json!({"sub": "1001", "exp": get_current_timestamp() + 600});
    let hmac = EncodingKey::from_secret(&[7_u8; 64]).unwrap();
    assert!(encode(&Header::new(Algorithm::RS256), &claims, &hmac).is_err());
    let rsa = EncodingKey::from_rsa_pem(RSA_PRIVATE).unwrap();
    let token = encode(&Header::new(Algorithm::RS256), &claims, &rsa).unwrap();
    let public = DecodingKey::from_rsa_pem(RSA_PUBLIC).unwrap();
    assert!(decode::<Value>(&token, &public, &Validation::new(Algorithm::ES256)).is_err());
}
