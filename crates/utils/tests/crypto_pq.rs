#[cfg(feature = "crypto-pq")]
mod pq_cases {
    use kxed_utils::crypto::pq::{
        ML_DSA_65_SIGNATURE_BYTES, ML_DSA_65_SIGNING_KEY_BYTES, ML_DSA_65_VERIFYING_KEY_BYTES,
        ML_KEM_768_CIPHERTEXT_BYTES, ML_KEM_768_DECAP_KEY_BYTES, ML_KEM_768_ENCAP_KEY_BYTES,
        ML_KEM_768_SHARED_SECRET_BYTES, PQ_ENVELOPE_VERSION_V1,
    };
    use kxed_utils::crypto::{
        pq_open, pq_seal, CipherError, MlDsa65KeyPair, MlDsa65Signature, MlDsa65VerifyingKey,
        MlKem768Ciphertext, MlKem768DecapsulationKey, MlKem768EncapsulationKey, MlKem768KeyPair,
    };

    #[test]
    fn ml_kem_768_round_trip_serialization_and_wrong_key() {
        let alice = MlKem768KeyPair::generate().unwrap();
        let ek_bytes = alice.encapsulation_key().to_bytes();
        let dk_bytes = alice.decapsulation_key().to_bytes();
        assert_eq!(ek_bytes.len(), ML_KEM_768_ENCAP_KEY_BYTES);
        assert_eq!(dk_bytes.len(), ML_KEM_768_DECAP_KEY_BYTES);

        let ek = MlKem768EncapsulationKey::from_bytes(&ek_bytes).unwrap();
        let dk = MlKem768DecapsulationKey::from_bytes(dk_bytes.as_slice()).unwrap();
        assert_eq!(&ek, alice.encapsulation_key());

        let (ct, sender_secret) = ek.encapsulate().unwrap();
        let ct_bytes = ct.to_bytes();
        assert_eq!(ct_bytes.len(), ML_KEM_768_CIPHERTEXT_BYTES);
        assert_eq!(
            sender_secret.as_bytes().len(),
            ML_KEM_768_SHARED_SECRET_BYTES
        );

        let ct_decoded = MlKem768Ciphertext::from_bytes(&ct_bytes).unwrap();
        let receiver_secret = dk.decapsulate(&ct_decoded).unwrap();
        assert_eq!(sender_secret, receiver_secret);

        let bob = MlKem768KeyPair::generate().unwrap();
        let wrong_secret = bob.decapsulation_key().decapsulate(&ct_decoded).unwrap();
        assert_ne!(sender_secret, wrong_secret);

        assert!(matches!(
            MlKem768EncapsulationKey::from_bytes(&[0u8; 16]),
            Err(CipherError::InvalidKeyLength { .. })
        ));
        assert!(matches!(
            MlKem768DecapsulationKey::from_bytes(&[0u8; 16]),
            Err(CipherError::InvalidKeyLength { .. })
        ));
        assert!(matches!(
            MlKem768Ciphertext::from_bytes(&[0u8; 16]),
            Err(CipherError::CiphertextTooShort)
        ));
    }

    #[test]
    fn pq_envelope_round_trip_and_rejects_tampering_or_wrong_key() {
        let recipient = MlKem768KeyPair::generate().unwrap();
        let other = MlKem768KeyPair::generate().unwrap();
        let aad = b"tenant:42|purpose:archive";
        let plaintext = b"long-term confidential payload protected by ML-KEM-768 + AES-256-GCM";

        let envelope = pq_seal(recipient.encapsulation_key(), aad, plaintext).unwrap();
        assert_eq!(envelope[0], PQ_ENVELOPE_VERSION_V1);
        assert_eq!(
            pq_open(recipient.decapsulation_key(), aad, &envelope).unwrap(),
            plaintext
        );

        assert!(matches!(
            pq_open(recipient.decapsulation_key(), b"wrong-aad", &envelope),
            Err(CipherError::DecryptFailed)
        ));
        assert!(matches!(
            pq_open(other.decapsulation_key(), aad, &envelope),
            Err(CipherError::DecryptFailed)
        ));

        let mut tampered_version = envelope.clone();
        tampered_version[0] ^= 0x02;
        assert!(matches!(
            pq_open(recipient.decapsulation_key(), aad, &tampered_version),
            Err(CipherError::DecryptFailed)
        ));

        let mut tampered_kem = envelope.clone();
        tampered_kem[10] ^= 0x01;
        assert!(matches!(
            pq_open(recipient.decapsulation_key(), aad, &tampered_kem),
            Err(CipherError::DecryptFailed)
        ));

        let mut tampered_body = envelope.clone();
        let last = tampered_body.len() - 1;
        tampered_body[last] ^= 0x80;
        assert!(matches!(
            pq_open(recipient.decapsulation_key(), aad, &tampered_body),
            Err(CipherError::DecryptFailed)
        ));

        assert!(matches!(
            pq_open(recipient.decapsulation_key(), aad, b"too-short"),
            Err(CipherError::CiphertextTooShort)
        ));
    }

    #[test]
    fn ml_dsa_65_sign_verify_serialization_and_rejects_tampering() {
        let keypair = MlDsa65KeyPair::generate().unwrap();
        let vk_bytes = keypair.verifying_key().to_bytes();
        let sk_bytes = keypair.to_signing_key_bytes();
        assert_eq!(vk_bytes.len(), ML_DSA_65_VERIFYING_KEY_BYTES);
        assert_eq!(sk_bytes.len(), ML_DSA_65_SIGNING_KEY_BYTES);

        let restored = MlDsa65KeyPair::from_signing_key_bytes(sk_bytes.as_slice()).unwrap();
        let vk = MlDsa65VerifyingKey::from_bytes(&vk_bytes).unwrap();
        assert_eq!(restored.verifying_key(), &vk);

        let message = b"kxed release manifest v1";
        let context = b"kxed.release.sign.v1";
        let sig = restored.sign(message, context).unwrap();
        let sig_bytes = sig.to_bytes();
        assert_eq!(sig_bytes.len(), ML_DSA_65_SIGNATURE_BYTES);
        let sig_decoded = MlDsa65Signature::from_bytes(&sig_bytes).unwrap();

        assert!(vk.verify(message, context, &sig_decoded).is_ok());
        assert!(keypair.verify(message, context, &sig_decoded).is_ok());

        assert!(matches!(
            vk.verify(b"tampered message", context, &sig_decoded),
            Err(CipherError::VerifyFailed)
        ));
        assert!(matches!(
            vk.verify(message, b"wrong-context", &sig_decoded),
            Err(CipherError::VerifyFailed)
        ));

        let mut bad_sig_bytes = sig_bytes;
        bad_sig_bytes[0] ^= 0x01;
        let bad_sig = MlDsa65Signature::from_bytes(&bad_sig_bytes).unwrap();
        assert!(matches!(
            vk.verify(message, context, &bad_sig),
            Err(CipherError::VerifyFailed)
        ));

        let other = MlDsa65KeyPair::generate().unwrap();
        assert!(matches!(
            other.verify(message, context, &sig_decoded),
            Err(CipherError::VerifyFailed)
        ));

        let oversized_ctx = [0x41u8; 256];
        assert!(matches!(
            restored.sign(message, &oversized_ctx),
            Err(CipherError::InvalidContextLength {
                max: 255,
                actual: 256,
            })
        ));
        assert!(matches!(
            vk.verify(message, &oversized_ctx, &sig_decoded),
            Err(CipherError::InvalidContextLength {
                max: 255,
                actual: 256,
            })
        ));
    }
}
