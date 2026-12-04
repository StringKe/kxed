#[cfg(feature = "crypto")]
mod crypto_cases {
    use kxed_utils::crypto::{
        aes128_cbc_decrypt_pkcs7, aes128_cbc_encrypt_pkcs7, aes256_cbc_decrypt_pkcs7,
        aes256_cbc_encrypt_pkcs7, aes256_gcm_decrypt, aes256_gcm_encrypt, aes256_gcm_open,
        aes256_gcm_seal, blake3_hex, hkdf_sha256, hmac_sha256, hmac_sha256_hex,
        is_constant_time_eq, matches_hmac_sha256, random_bytes, sha256_hex, verify_hmac_sha256,
        CipherError,
    };

    #[test]
    fn hashing_hmac_hkdf_and_constant_time_compare_match_standard_vectors() {
        let rand_a = random_bytes(32).unwrap();
        let rand_b = random_bytes(32).unwrap();
        assert_eq!(rand_a.len(), 32);
        assert_ne!(rand_a, rand_b);

        assert!(is_constant_time_eq(b"secret", b"secret"));
        assert!(!is_constant_time_eq(b"secret", b"secreT"));
        assert!(!is_constant_time_eq(b"secret", b"short"));

        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(blake3_hex(b"abc").len(), 64);

        let tag = hmac_sha256(b"key", b"message");
        assert_eq!(hmac_sha256_hex(b"key", b"message").len(), 64);
        assert!(matches_hmac_sha256(b"key", b"message", &tag));
        assert!(verify_hmac_sha256(b"key", b"message", &tag).is_ok());
        assert!(matches!(
            verify_hmac_sha256(b"key", b"tampered", &tag),
            Err(CipherError::VerifyFailed)
        ));

        let derived = hkdf_sha256(b"ikm-material", Some(b"salt"), b"kxed-utils", 42).unwrap();
        assert_eq!(derived.len(), 42);
        assert!(matches!(
            hkdf_sha256(b"ikm", None, b"info", 256 * 32),
            Err(CipherError::InvalidOutputLength { .. })
        ));
    }

    #[test]
    fn aes_gcm_and_cbc_round_trip_and_reject_tampering_or_bad_lengths() {
        let key256 = [0x11u8; 32];
        let nonce = [0x22u8; 12];
        let aad = b"tenant:7";
        let plaintext = b"sensitive analytics payload";

        let ct = aes256_gcm_encrypt(&key256, &nonce, plaintext, aad).unwrap();
        assert_eq!(
            aes256_gcm_decrypt(&key256, &nonce, &ct, aad).unwrap(),
            plaintext
        );
        assert!(matches!(
            aes256_gcm_decrypt(&key256, &nonce, &ct, b"wrong-aad"),
            Err(CipherError::DecryptFailed)
        ));

        let sealed = aes256_gcm_seal(&key256, plaintext, aad).unwrap();
        assert_eq!(aes256_gcm_open(&key256, &sealed, aad).unwrap(), plaintext);
        assert!(matches!(
            aes256_gcm_open(&key256, b"short", aad),
            Err(CipherError::CiphertextTooShort)
        ));

        let key128 = [0x42u8; 16];
        let iv = [0x24u8; 16];
        for sample in [
            &b""[..],
            &b"0123456789abcdef"[..],
            &b"hello world! cbc test"[..],
        ] {
            let enc128 = aes128_cbc_encrypt_pkcs7(&key128, &iv, sample).unwrap();
            assert_eq!(
                aes128_cbc_decrypt_pkcs7(&key128, &iv, &enc128).unwrap(),
                sample
            );

            let enc256 = aes256_cbc_encrypt_pkcs7(&key256, &iv, sample).unwrap();
            assert_eq!(
                aes256_cbc_decrypt_pkcs7(&key256, &iv, &enc256).unwrap(),
                sample
            );
        }

        let mut bad_cbc = aes256_cbc_encrypt_pkcs7(&key256, &iv, b"padding check").unwrap();
        let last = bad_cbc.len() - 1;
        bad_cbc[last] ^= 0xff;
        assert!(matches!(
            aes256_cbc_decrypt_pkcs7(&key256, &iv, &bad_cbc),
            Err(CipherError::DecryptFailed)
        ));
    }
}

#[cfg(feature = "crypto-rsa")]
mod rsa_cases {
    use kxed_utils::crypto::{CipherError, RsaPrivateKey, RsaPublicKey};

    #[test]
    fn rsa_pem_der_oaep_and_pkcs1v15_round_trip_and_verify() {
        let private_key = RsaPrivateKey::generate(2048).unwrap();
        let public_key = private_key.to_public_key();
        assert_eq!(public_key.key_bits(), 2048);

        let pkcs8_priv = private_key.to_pkcs8_pem().unwrap();
        let pkcs1_priv = private_key.to_pkcs1_pem().unwrap();
        let pkcs8_pub = public_key.to_pkcs8_pem().unwrap();
        let pkcs1_pub = public_key.to_pkcs1_pem().unwrap();

        let loaded_priv = RsaPrivateKey::from_pem(&pkcs8_priv).unwrap();
        let loaded_priv_pkcs1 = RsaPrivateKey::from_pem(&pkcs1_priv).unwrap();
        let loaded_pub = RsaPublicKey::from_pem(&pkcs8_pub).unwrap();
        let loaded_pub_pkcs1 = RsaPublicKey::from_pem(&pkcs1_pub).unwrap();
        assert_eq!(loaded_pub, loaded_pub_pkcs1);

        let pub_der = public_key.to_pkcs8_der().unwrap();
        let priv_der = private_key.to_pkcs8_der().unwrap();
        assert_eq!(RsaPublicKey::from_der(&pub_der).unwrap(), public_key);
        let loaded_priv_der = RsaPrivateKey::from_der(&priv_der).unwrap();

        let envelope_key = b"32-byte-aes-session-key-material";
        let oaep_ct = loaded_pub.encrypt_oaep_sha256(envelope_key).unwrap();
        assert_eq!(
            loaded_priv.decrypt_oaep_sha256(&oaep_ct).unwrap(),
            envelope_key
        );

        let pkcs1_ct = loaded_pub.encrypt_pkcs1v15(envelope_key).unwrap();
        assert_eq!(
            loaded_priv_pkcs1.decrypt_pkcs1v15(&pkcs1_ct).unwrap(),
            envelope_key
        );

        let message = b"kxed webhook payload";
        let sig = loaded_priv_der.sign_pkcs1v15_sha256(message).unwrap();
        assert!(loaded_pub.verify_pkcs1v15_sha256(message, &sig).is_ok());
        assert!(matches!(
            loaded_pub.verify_pkcs1v15_sha256(b"tampered", &sig),
            Err(CipherError::VerifyFailed)
        ));

        let pss_sig = loaded_priv.sign_pss_sha256(message).unwrap();
        assert!(loaded_pub.verify_pss_sha256(message, &pss_sig).is_ok());

        assert!(matches!(
            RsaPrivateKey::generate(1024),
            Err(CipherError::KeyTooWeak {
                min_bits: 2048,
                actual_bits: 1024,
            })
        ));
    }
}

#[cfg(feature = "id")]
mod id_cases {
    use kxed_utils::id::{
        canonical_json_blake3, canonical_json_string, canonical_json_u64, new_ulid, new_uuid_v7,
        new_uuid_v7_bytes, random_short_id, random_short_id_with_alphabet, IdError,
    };
    use serde_json::json;

    #[test]
    fn time_ordered_ids_short_codes_and_canonical_json_fingerprints_are_consistent() {
        let u7 = new_uuid_v7();
        assert_eq!(u7.len(), 36);
        assert_eq!(new_uuid_v7_bytes().len(), 16);

        let ulid_text = new_ulid();
        assert_eq!(ulid_text.len(), 26);

        let short = random_short_id(21).unwrap();
        assert_eq!(short.len(), 21);
        let digits = random_short_id_with_alphabet(16, "0123456789").unwrap();
        assert!(digits.bytes().all(|byte| byte.is_ascii_digit()));
        assert!(matches!(
            random_short_id_with_alphabet(8, ""),
            Err(IdError::InvalidAlphabet(_))
        ));

        let left = json!({ "b": 2, "a": { "z": true, "y": [1, 2, 3] } });
        let right = json!({ "a": { "y": [1, 2, 3], "z": true }, "b": 2 });
        assert_eq!(
            canonical_json_string(&left),
            r#"{"a":{"y":[1,2,3],"z":true},"b":2}"#
        );
        assert_eq!(canonical_json_blake3(&left), canonical_json_blake3(&right));
        assert_eq!(canonical_json_u64(&left), canonical_json_u64(&right));
    }
}
