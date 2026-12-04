#[cfg(feature = "crypto")]
mod crypto_compat_cases {
    use kxed_utils::codec::{decode_base64 as base64_decode, encode_base64 as base64_encode};
    use kxed_utils::crypto::{
        aes128_gcm_decrypt, aes128_gcm_encrypt, aes128_gcm_open, aes128_gcm_seal,
        chacha20_poly1305_decrypt, chacha20_poly1305_encrypt, chacha20_poly1305_open,
        chacha20_poly1305_seal, hkdf_sha512, hmac_sha384, hmac_sha384_hex, hmac_sha512,
        hmac_sha512_hex, legacy_hmac_sha1, legacy_hmac_sha1_hex, legacy_md5_bytes, legacy_md5_hex,
        legacy_sha1_bytes, legacy_sha1_hex, sha384_bytes, sha384_hex, sha512_bytes, sha512_hex,
        verify_hmac_sha384, verify_hmac_sha512, verify_legacy_hmac_sha1,
        xchacha20_poly1305_decrypt, xchacha20_poly1305_encrypt, xchacha20_poly1305_open,
        xchacha20_poly1305_seal, CipherError, Fernet, LaravelCipher, LaravelCrypt,
    };

    #[test]
    fn modern_aead_variants_round_trip_and_reject_tampering() {
        let key128 = [0x31u8; 16];
        let key256 = [0x7au8; 32];
        let nonce12 = [0x12u8; 12];
        let nonce24 = [0x24u8; 24];
        let aad = b"tenant:99";
        let plaintext = b"aead cross-ecosystem payload";

        let ct128 = aes128_gcm_encrypt(&key128, &nonce12, plaintext, aad).unwrap();
        assert_eq!(
            aes128_gcm_decrypt(&key128, &nonce12, &ct128, aad).unwrap(),
            plaintext
        );
        assert!(matches!(
            aes128_gcm_decrypt(&key128, &nonce12, &ct128, b"bad-aad"),
            Err(CipherError::DecryptFailed)
        ));
        let sealed128 = aes128_gcm_seal(&key128, plaintext, aad).unwrap();
        assert_eq!(
            aes128_gcm_open(&key128, &sealed128, aad).unwrap(),
            plaintext
        );
        assert!(matches!(
            aes128_gcm_open(&key128, b"short", aad),
            Err(CipherError::CiphertextTooShort)
        ));

        let ct_cc = chacha20_poly1305_encrypt(&key256, &nonce12, plaintext, aad).unwrap();
        assert_eq!(
            chacha20_poly1305_decrypt(&key256, &nonce12, &ct_cc, aad).unwrap(),
            plaintext
        );
        let sealed_cc = chacha20_poly1305_seal(&key256, plaintext, aad).unwrap();
        assert_eq!(
            chacha20_poly1305_open(&key256, &sealed_cc, aad).unwrap(),
            plaintext
        );
        assert!(matches!(
            chacha20_poly1305_open(&key256, &sealed_cc, b"bad"),
            Err(CipherError::DecryptFailed)
        ));

        let ct_xcc = xchacha20_poly1305_encrypt(&key256, &nonce24, plaintext, aad).unwrap();
        assert_eq!(
            xchacha20_poly1305_decrypt(&key256, &nonce24, &ct_xcc, aad).unwrap(),
            plaintext
        );
        let sealed_xcc = xchacha20_poly1305_seal(&key256, plaintext, aad).unwrap();
        assert_eq!(
            xchacha20_poly1305_open(&key256, &sealed_xcc, aad).unwrap(),
            plaintext
        );
        assert!(matches!(
            xchacha20_poly1305_open(&key256, b"short", aad),
            Err(CipherError::CiphertextTooShort)
        ));
    }

    #[test]
    fn laravel_crypt_supports_all_ciphers_rotation_and_rejects_tampering() {
        let key256_old = [0x11u8; 32];
        let key256_new = [0x22u8; 32];
        let app_key = format!("base64:{}", base64_encode(&key256_new));

        for cipher in [
            LaravelCipher::Aes256Cbc,
            LaravelCipher::Aes256Gcm,
            LaravelCipher::Aes128Cbc,
            LaravelCipher::Aes128Gcm,
        ] {
            let (old_slice, new_slice) = match cipher {
                LaravelCipher::Aes256Cbc | LaravelCipher::Aes256Gcm => {
                    (&key256_old[..], &key256_new[..])
                }
                LaravelCipher::Aes128Cbc | LaravelCipher::Aes128Gcm => {
                    (&key256_old[..16], &key256_new[..16])
                }
            };
            let old_crypt = LaravelCrypt::new(old_slice, cipher).unwrap();
            let rotated = LaravelCrypt::new(new_slice, cipher)
                .unwrap()
                .with_previous_key(old_slice)
                .unwrap();

            let legacy_token = old_crypt.encrypt_string("rotated-secret").unwrap();
            assert_eq!(
                rotated.decrypt_string(&legacy_token).unwrap(),
                "rotated-secret"
            );

            let fresh_token = rotated.encrypt_raw(b"binary-bytes").unwrap();
            assert_eq!(rotated.decrypt_raw(&fresh_token).unwrap(), b"binary-bytes");
        }

        let cbc = LaravelCrypt::from_app_key(&app_key, LaravelCipher::Aes256Cbc).unwrap();
        let token = cbc.encrypt_string("tamper-check").unwrap();
        for field in ["iv", "value", "mac"] {
            let mut json: serde_json::Value =
                serde_json::from_slice(&base64_decode(&token).unwrap()).unwrap();
            let orig = json[field].as_str().unwrap();
            let replacement = if orig.starts_with('a') { 'b' } else { 'a' };
            let tampered_val = format!("{replacement}{}", &orig[1..]);
            json[field] = serde_json::Value::String(tampered_val);
            let bad_token = base64_encode(&serde_json::to_vec(&json).unwrap());
            assert!(matches!(
                cbc.decrypt_string(&bad_token),
                Err(CipherError::DecryptFailed)
            ));
        }

        let gcm = LaravelCrypt::from_app_key(&app_key, LaravelCipher::Aes256Gcm).unwrap();
        let gcm_token = gcm.encrypt_string("gcm-tamper").unwrap();
        for field in ["iv", "value", "tag"] {
            let mut json: serde_json::Value =
                serde_json::from_slice(&base64_decode(&gcm_token).unwrap()).unwrap();
            let orig = json[field].as_str().unwrap();
            let mut bytes = base64_decode(orig).unwrap();
            bytes[0] ^= 0xff;
            json[field] = serde_json::Value::String(base64_encode(&bytes));
            let bad_token = base64_encode(&serde_json::to_vec(&json).unwrap());
            assert!(matches!(
                gcm.decrypt_string(&bad_token),
                Err(CipherError::DecryptFailed)
            ));
        }
    }

    #[test]
    fn fernet_round_trip_ttl_and_rejects_tampering() {
        let key = Fernet::generate_key().unwrap();
        assert_eq!(key.len(), 44);
        let fernet = Fernet::from_urlsafe_base64(&key).unwrap();
        let token = fernet.encrypt(b"python-interop-payload").unwrap();
        assert_eq!(fernet.decrypt(&token).unwrap(), b"python-interop-payload");
        assert_eq!(
            fernet.decrypt_with_ttl(&token, 60).unwrap(),
            b"python-interop-payload"
        );

        let mut bad_chars: Vec<u8> = token.into_bytes();
        let idx = bad_chars.len() - 4;
        bad_chars[idx] = if bad_chars[idx] == b'A' { b'B' } else { b'A' };
        let bad_token = String::from_utf8(bad_chars).unwrap();
        assert!(matches!(
            fernet.decrypt(&bad_token),
            Err(CipherError::DecryptFailed)
        ));
    }

    #[test]
    fn digests_hmacs_hkdf_and_legacy_interop_match_standard_vectors() {
        assert_eq!(sha384_bytes(b"abc").len(), 48);
        assert_eq!(
            sha384_hex(b"abc"),
            "cb00753f45a35e8bb5a03d699ac65007272c32ab0eded1631a8b605a43ff5bed8086072ba1e7cc2358baeca134c825a7"
        );
        assert_eq!(sha512_bytes(b"abc").len(), 64);
        assert_eq!(
            sha512_hex(b"abc"),
            "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f"
        );

        let tag384 = hmac_sha384(b"key", b"msg");
        assert_eq!(hmac_sha384_hex(b"key", b"msg").len(), 96);
        assert!(verify_hmac_sha384(b"key", b"msg", &tag384).is_ok());
        assert!(matches!(
            verify_hmac_sha384(b"key", b"bad", &tag384),
            Err(CipherError::VerifyFailed)
        ));

        let tag512 = hmac_sha512(b"key", b"msg");
        assert_eq!(hmac_sha512_hex(b"key", b"msg").len(), 128);
        assert!(verify_hmac_sha512(b"key", b"msg", &tag512).is_ok());
        assert!(matches!(
            verify_hmac_sha512(b"key", b"bad", &tag512),
            Err(CipherError::VerifyFailed)
        ));

        let derived = hkdf_sha512(b"ikm", Some(b"salt"), b"info", 64).unwrap();
        assert_eq!(derived.len(), 64);
        assert!(matches!(
            hkdf_sha512(b"ikm", None, b"info", 256 * 64),
            Err(CipherError::InvalidOutputLength { .. })
        ));

        assert_eq!(legacy_sha1_bytes(b"abc").len(), 20);
        assert_eq!(
            legacy_sha1_hex(b"abc"),
            "a9993e364706816aba3e25717850c26c9cd0d89d"
        );
        let tag_sha1 = legacy_hmac_sha1(b"key", b"The quick brown fox jumps over the lazy dog");
        assert_eq!(
            legacy_hmac_sha1_hex(b"key", b"The quick brown fox jumps over the lazy dog"),
            "de7c9b85b8b78aa6bc8a7a36f70a90701c9db4d9"
        );
        assert!(verify_legacy_hmac_sha1(
            b"key",
            b"The quick brown fox jumps over the lazy dog",
            &tag_sha1
        )
        .is_ok());
        assert!(matches!(
            verify_legacy_hmac_sha1(b"key", b"tampered", &tag_sha1),
            Err(CipherError::VerifyFailed)
        ));

        assert_eq!(legacy_md5_bytes(b"abc").len(), 16);
        assert_eq!(legacy_md5_hex(b"abc"), "900150983cd24fb0d6963f7d28e17f72");
    }
}
