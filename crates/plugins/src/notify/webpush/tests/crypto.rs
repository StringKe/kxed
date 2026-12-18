use crate::notify::webpush::crypto::{derive_content_keys, encrypt_with_materials};
use crate::notify::webpush::{
    encrypt_web_push_payload, sign_vapid_jwt, WebPushConfig, WebPushError, WebPushMessage,
    WebPushSubscription, MAX_WEBPUSH_PAYLOAD_BYTES,
};
use crate::p256_key::derive_public_key;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use base64::Engine;
use kxed_core::{CallFailure, FailureClass};
use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_128_GCM};
use ring::agreement::{agree_ephemeral, EphemeralPrivateKey, UnparsedPublicKey, ECDH_P256};
use ring::rand::{SecureRandom, SystemRandom};
use ring::signature::{
    EcdsaKeyPair, KeyPair, UnparsedPublicKey as VerifyPublicKey, ECDSA_P256_SHA256_FIXED,
    ECDSA_P256_SHA256_FIXED_SIGNING,
};
use serde_json::Value;
use std::time::Duration;

fn decode_b64url(value: &str) -> Vec<u8> {
    URL_SAFE_NO_PAD.decode(value).unwrap()
}

fn decrypt_aes128gcm(
    ua_private: EphemeralPrivateKey,
    ua_public: &[u8; 65],
    auth_secret: &[u8; 16],
    body: &[u8],
) -> Vec<u8> {
    assert!(body.len() >= 86 + 1 + 16);
    let salt: [u8; 16] = body[0..16].try_into().unwrap();
    let rs = u32::from_be_bytes(body[16..20].try_into().unwrap());
    assert_eq!(rs, 4_096);
    assert_eq!(body[20], 65);
    let as_public: [u8; 65] = body[21..86].try_into().unwrap();
    let peer = UnparsedPublicKey::new(&ECDH_P256, as_public.as_slice());
    let shared = agree_ephemeral(ua_private, &peer, |secret| Ok::<_, ()>(secret.to_vec()))
        .unwrap()
        .unwrap();
    let keys = derive_content_keys(ua_public, auth_secret, &as_public, &shared, &salt).unwrap();
    let key = LessSafeKey::new(UnboundKey::new(&AES_128_GCM, &*keys.cek).unwrap());
    let mut buf = body[86..].to_vec();
    let plain = key
        .open_in_place(
            Nonce::assume_unique_for_key(*keys.nonce),
            Aad::empty(),
            &mut buf,
        )
        .unwrap();
    let end = plain
        .iter()
        .rposition(|&b| b != 0)
        .expect("padding delimiter present");
    assert_eq!(plain[end], 0x02);
    plain[..end].to_vec()
}

#[test]
fn p256_raw_private_key_and_pkcs8_pem_derive_matching_public_key() {
    let rng = SystemRandom::new();
    for _ in 0..4 {
        let doc = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &rng).unwrap();
        let ring_pair =
            EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, doc.as_ref(), &rng).unwrap();
        let expected_pub = ring_pair.public_key().as_ref();
        let expected_pub_b64 = URL_SAFE_NO_PAD.encode(expected_pub);

        let raw_private: [u8; 32] = doc.as_ref()[36..68].try_into().unwrap();
        assert_eq!(
            derive_public_key(&raw_private).unwrap().as_slice(),
            expected_pub
        );

        let raw_cfg = WebPushConfig::new(
            "mailto:ops@example.com",
            URL_SAFE_NO_PAD.encode(raw_private),
        );
        assert_eq!(
            raw_cfg.vapid_public_key_base64url().unwrap(),
            expected_pub_b64
        );

        let pem = format!(
            "-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----",
            STANDARD.encode(doc.as_ref())
        );
        let pem_cfg = WebPushConfig::new("https://example.com", pem);
        assert_eq!(
            pem_cfg.vapid_public_key_base64url().unwrap(),
            expected_pub_b64
        );
    }
}

#[test]
fn vapid_jwt_signature_verifies_with_ring_ecdsa_public_key() {
    let rng = SystemRandom::new();
    let doc = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &rng).unwrap();
    let raw_private = URL_SAFE_NO_PAD.encode(&doc.as_ref()[36..68]);
    let config = WebPushConfig::new("mailto:push@example.com", raw_private)
        .with_vapid_expiration(Duration::from_secs(7_200));
    let public_key = decode_b64url(&config.vapid_public_key_base64url().unwrap());

    let jwt = sign_vapid_jwt(
        &config,
        "https://fcm.googleapis.com:443/fcm/send/device-123",
        1_700_000_000,
    )
    .unwrap();
    let parts: Vec<&str> = jwt.split('.').collect();
    assert_eq!(parts.len(), 3);

    let header: Value = serde_json::from_slice(&decode_b64url(parts[0])).unwrap();
    assert_eq!(header["typ"], "JWT");
    assert_eq!(header["alg"], "ES256");

    let claims: Value = serde_json::from_slice(&decode_b64url(parts[1])).unwrap();
    assert_eq!(claims["aud"], "https://fcm.googleapis.com");
    assert_eq!(claims["exp"], 1_700_007_200);
    assert_eq!(claims["sub"], "mailto:push@example.com");

    let signing_input = format!("{}.{}", parts[0], parts[1]);
    let signature = decode_b64url(parts[2]);
    assert_eq!(signature.len(), 64);
    VerifyPublicKey::new(&ECDSA_P256_SHA256_FIXED, &public_key)
        .verify(signing_input.as_bytes(), &signature)
        .expect("VAPID ES256 signature must verify");
}

#[test]
fn rfc_8291_appendix_a_test_vector_matches_byte_for_byte() {
    let ua_private: [u8; 32] = decode_b64url("q1dXpw3UpT5VOmu_cf_v6ih07Aems3njxI-JWgLcM94")
        .try_into()
        .unwrap();
    let ua_public: [u8; 65] = decode_b64url(
        "BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4",
    )
    .try_into()
    .unwrap();
    let as_private: [u8; 32] = decode_b64url("yfWPiYE-n46HLnH0KqZOF1fJJU3MYrct3AELtAQ-oRw")
        .try_into()
        .unwrap();
    let as_public: [u8; 65] = decode_b64url(
        "BP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A8",
    )
    .try_into()
    .unwrap();
    let auth_secret: [u8; 16] = decode_b64url("BTBZMqHH6r4Tts7J_aSIgg").try_into().unwrap();
    let salt: [u8; 16] = decode_b64url("DGv6ra1nlYgDCS1FRnbzlw").try_into().unwrap();

    assert_eq!(derive_public_key(&ua_private).unwrap(), ua_public);
    assert_eq!(derive_public_key(&as_private).unwrap(), as_public);
    use aws_lc_rs::agreement::{self, PrivateKey, ECDH_P256};
    let private = PrivateKey::from_private_key(&ECDH_P256, &as_private).unwrap();
    let peer = agreement::UnparsedPublicKey::new(&ECDH_P256, &ua_public);
    let secret = agreement::agree(&private, peer, (), |bytes| Ok(bytes.to_vec())).unwrap();
    let ecdh_secret = secret.as_slice();
    assert_eq!(
        URL_SAFE_NO_PAD.encode(ecdh_secret),
        "kyrL1jIIOHEzg3sM2ZWRHDRB62YACZhhSlknJ672kSs"
    );

    let keys =
        derive_content_keys(&ua_public, &auth_secret, &as_public, ecdh_secret, &salt).unwrap();
    assert_eq!(URL_SAFE_NO_PAD.encode(*keys.cek), "oIhVW04MRdy2XN9CiKLxTg");
    assert_eq!(URL_SAFE_NO_PAD.encode(*keys.nonce), "4h_95klXJ5E_qnoN");

    let plaintext = b"When I grow up, I want to be a watermelon";
    let body = encrypt_with_materials(
        &ua_public,
        &auth_secret,
        &as_public,
        ecdh_secret,
        &salt,
        plaintext,
    )
    .unwrap();
    let expected = concat!(
        "DGv6ra1nlYgDCS1FRnbzlwAAEABBBP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27ml",
        "mlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A_yl95bQpu6cVPT",
        "pK4Mqgkf1CXztLVBSt2Ks3oZwbuwXPXLWyouBWLVWGNWQexSgSxsj_Qulcy4a-fN",
    );
    assert_eq!(URL_SAFE_NO_PAD.encode(&body), expected);
}

#[test]
fn encrypted_webpush_payload_round_trip_decrypts_for_receiver() {
    let rng = SystemRandom::new();
    let max_payload = vec![b'x'; MAX_WEBPUSH_PAYLOAD_BYTES];
    for plaintext in [
        b"".as_slice(),
        b"{\"title\":\"Invoice #42\",\"amount\":199}".as_slice(),
        max_payload.as_slice(),
    ] {
        let ua_private = EphemeralPrivateKey::generate(&ECDH_P256, &rng).unwrap();
        let ua_public: [u8; 65] = ua_private
            .compute_public_key()
            .unwrap()
            .as_ref()
            .try_into()
            .unwrap();
        let mut auth = [0u8; 16];
        rng.fill(&mut auth).unwrap();

        let body = encrypt_web_push_payload(&ua_public, &auth, plaintext).unwrap();
        let decrypted = decrypt_aes128gcm(ua_private, &ua_public, &auth, &body);
        assert_eq!(decrypted, plaintext);
    }

    let oversized = vec![0u8; MAX_WEBPUSH_PAYLOAD_BYTES + 1];
    let ua_private = EphemeralPrivateKey::generate(&ECDH_P256, &rng).unwrap();
    let ua_public = ua_private.compute_public_key().unwrap();
    let err = encrypt_web_push_payload(ua_public.as_ref(), &[7u8; 16], &oversized).unwrap_err();
    assert!(matches!(err, WebPushError::PayloadTooLarge { .. }));
    assert_eq!(err.code(), "notify_webpush_too_large");
    assert_eq!(err.class(), FailureClass::Settled);
}

#[test]
fn invalid_webpush_config_and_subscription_are_rejected() {
    let rng = SystemRandom::new();
    let doc = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &rng).unwrap();
    let raw_private = URL_SAFE_NO_PAD.encode(&doc.as_ref()[36..68]);

    let bad_subject = WebPushConfig::new("http://insecure.example.com", raw_private.clone())
        .validate()
        .unwrap_err();
    assert_eq!(bad_subject.code(), "notify_invalid_config");

    let bad_exp = WebPushConfig::new("mailto:a@example.com", raw_private)
        .with_vapid_expiration(Duration::from_secs(25 * 3_600))
        .validate()
        .unwrap_err();
    assert_eq!(bad_exp.code(), "notify_invalid_config");

    let bad_sub = WebPushSubscription::new(
        "http://push.example.com/send",
        URL_SAFE_NO_PAD.encode([0x04; 65]),
        URL_SAFE_NO_PAD.encode([1u8; 16]),
    );
    let err = bad_sub.validate(false).err().unwrap();
    assert_eq!(err.code(), "notify_invalid_subscription");

    let bad_topic = WebPushMessage::text(bad_sub, "hi").topic("invalid topic!");
    let err = bad_topic.validate_topic().unwrap_err();
    assert_eq!(err.code(), "notify_invalid_request");
}

#[test]
fn webpush_rejects_out_of_range_private_scalars_before_signing() {
    for byte in [0, u8::MAX] {
        let config =
            WebPushConfig::new("mailto:ops@example.com", URL_SAFE_NO_PAD.encode([byte; 32]));
        assert!(matches!(
            config.vapid_public_key_base64url(),
            Err(WebPushError::InvalidConfig(reason)) if reason == "VAPID private key scalar must be in 1..n"
        ));
    }
}
