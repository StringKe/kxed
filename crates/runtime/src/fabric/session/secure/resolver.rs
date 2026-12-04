//! 基于 `ring` 的 Noise 密码学解析器：在 `snow::resolvers::RingResolver` 之上补齐 X25519 临时密钥交换，
//! 让 Fabric 握手统一收敛到 `ring`，彻底移除对 `curve25519-dalek` 的依赖。

use ring::agreement::{agree_ephemeral, EphemeralPrivateKey, UnparsedPublicKey, X25519};
use ring::rand::SystemRandom;
use snow::params::{CipherChoice, DHChoice, HashChoice, NoiseParams};
use snow::resolvers::{CryptoResolver, RingResolver};
use snow::types::{Cipher, Dh, Hash, Random};
use std::sync::Mutex;

const X25519_LEN: usize = 32;

struct RingNoiseResolver;

impl CryptoResolver for RingNoiseResolver {
    fn resolve_rng(&self) -> Option<Box<dyn Random>> {
        RingResolver.resolve_rng()
    }

    fn resolve_dh(&self, choice: &DHChoice) -> Option<Box<dyn Dh>> {
        match choice {
            DHChoice::Curve25519 => Some(Box::new(RingX25519::default())),
            _ => None,
        }
    }

    fn resolve_hash(&self, choice: &HashChoice) -> Option<Box<dyn Hash>> {
        RingResolver.resolve_hash(choice)
    }

    fn resolve_cipher(&self, choice: &CipherChoice) -> Option<Box<dyn Cipher>> {
        RingResolver.resolve_cipher(choice)
    }
}

#[derive(Default)]
struct RingX25519 {
    private: Mutex<Option<EphemeralPrivateKey>>,
    public: [u8; X25519_LEN],
}

impl Dh for RingX25519 {
    fn name(&self) -> &'static str {
        "25519"
    }

    fn pub_len(&self) -> usize {
        X25519_LEN
    }

    fn priv_len(&self) -> usize {
        X25519_LEN
    }

    fn set(&mut self, _privkey: &[u8]) {
        unreachable!("Fabric Noise_NNpsk0 uses ephemeral X25519 keys only")
    }

    fn generate(&mut self, _rng: &mut dyn Random) -> Result<(), snow::Error> {
        let rng = SystemRandom::new();
        let key = EphemeralPrivateKey::generate(&X25519, &rng).map_err(|_| snow::Error::Rng)?;
        let pubkey = key.compute_public_key().map_err(|_| snow::Error::Dh)?;
        if pubkey.as_ref().len() != X25519_LEN {
            return Err(snow::Error::Dh);
        }
        self.public.copy_from_slice(pubkey.as_ref());
        *self.private.lock().unwrap_or_else(|e| e.into_inner()) = Some(key);
        Ok(())
    }

    fn pubkey(&self) -> &[u8] {
        &self.public
    }

    fn privkey(&self) -> &[u8] {
        &[]
    }

    fn dh(&self, pubkey: &[u8], out: &mut [u8]) -> Result<(), snow::Error> {
        if pubkey.len() < X25519_LEN || out.len() < X25519_LEN {
            return Err(snow::Error::Dh);
        }
        let key = self
            .private
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
            .ok_or(snow::Error::Dh)?;
        let peer = UnparsedPublicKey::new(&X25519, &pubkey[..X25519_LEN]);
        agree_ephemeral(key, &peer, |shared| {
            out[..X25519_LEN].copy_from_slice(shared);
        })
        .map_err(|_| snow::Error::Dh)
    }
}

pub(super) fn noise_builder<'a>(params: NoiseParams) -> snow::Builder<'a> {
    snow::Builder::with_resolver(params, Box::new(RingNoiseResolver))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct DummyRng;
    impl Random for DummyRng {
        fn try_fill_bytes(&mut self, _dest: &mut [u8]) -> Result<(), snow::Error> {
            Ok(())
        }
    }

    #[test]
    fn ring_x25519_agrees_on_shared_secret_and_rejects_low_order_point() {
        let mut alice = RingX25519::default();
        let mut bob = RingX25519::default();
        alice.generate(&mut DummyRng).unwrap();
        bob.generate(&mut DummyRng).unwrap();
        let mut secret_a = [0u8; X25519_LEN];
        let mut secret_b = [0u8; X25519_LEN];
        alice.dh(bob.pubkey(), &mut secret_a).unwrap();
        bob.dh(alice.pubkey(), &mut secret_b).unwrap();
        assert_eq!(secret_a, secret_b);
        assert_ne!(secret_a, [0u8; X25519_LEN]);

        let mut check = RingX25519::default();
        check.generate(&mut DummyRng).unwrap();
        let mut bad = [0u8; X25519_LEN];
        assert!(check.dh(&[0u8; X25519_LEN], &mut bad).is_err());
    }

    // 属性测试：覆盖 ring X25519 解析器单次使用、低阶点拒绝、短缓冲防护与 Noise_NNpsk0 往返（对应 fix 775f1d0f2）。
    proptest::proptest! {
        #![proptest_config(proptest::prelude::ProptestConfig::with_cases(32))]

        #[test]
        fn ring_noise_handshake_round_trips_arbitrary_psk_and_payload(
            psk in proptest::prelude::any::<[u8; 32]>(),
            payload in proptest::collection::vec(proptest::prelude::any::<u8>(), 0..=1024),
        ) {
            let params: NoiseParams = "Noise_NNpsk0_25519_ChaChaPoly_SHA256".parse().unwrap();
            let mut initiator = noise_builder(params.clone())
                .psk(0, &psk)
                .unwrap()
                .build_initiator()
                .unwrap();
            let mut responder = noise_builder(params)
                .psk(0, &psk)
                .unwrap()
                .build_responder()
                .unwrap();

            let mut msg1 = [0u8; 256];
            let mut msg2 = [0u8; 256];
            let mut recv = [0u8; 256];
            let n1 = initiator.write_message(&[], &mut msg1).unwrap();
            responder.read_message(&msg1[..n1], &mut recv).unwrap();
            let n2 = responder.write_message(&[], &mut msg2).unwrap();
            initiator.read_message(&msg2[..n2], &mut recv).unwrap();

            let mut tx = initiator.into_transport_mode().unwrap();
            let mut rx = responder.into_transport_mode().unwrap();
            let mut ct = vec![0u8; payload.len() + 64];
            let mut pt = vec![0u8; payload.len() + 64];
            let ct_len = tx.write_message(&payload, &mut ct).unwrap();
            let pt_len = rx.read_message(&ct[..ct_len], &mut pt).unwrap();
            proptest::prop_assert_eq!(&pt[..pt_len], payload.as_slice());
        }

        #[test]
        fn ring_x25519_rejects_short_buffers_and_double_use(
            short_pub in proptest::collection::vec(proptest::prelude::any::<u8>(), 0..X25519_LEN),
            short_out_len in 0usize..X25519_LEN,
        ) {
            let mut alice = RingX25519::default();
            let mut bob = RingX25519::default();
            alice.generate(&mut DummyRng).unwrap();
            bob.generate(&mut DummyRng).unwrap();

            let mut out = [0u8; X25519_LEN];
            proptest::prop_assert!(alice.dh(&short_pub, &mut out).is_err());
            let mut short_out = vec![0u8; short_out_len];
            proptest::prop_assert!(alice.dh(bob.pubkey(), &mut short_out).is_err());

            // 合法协商成功后，临时私钥已被 take 消耗，二次调用必须拒绝。
            alice.dh(bob.pubkey(), &mut out).unwrap();
            let mut again = [0u8; X25519_LEN];
            proptest::prop_assert!(alice.dh(bob.pubkey(), &mut again).is_err());
        }
    }
}
