use crate::LivecellRuntime;

#[test]
fn set_recovery_keys_ignores_empty_and_rejects_second_install() {
    let runtime = LivecellRuntime::default();
    runtime.set_recovery_keys(Vec::new()).unwrap();
    runtime.set_recovery_keys(vec![[1; 32]]).unwrap();
    assert!(runtime.set_recovery_keys(vec![[2; 32]]).is_err());
}

#[cfg(feature = "fly")]
mod property_tests {
    use super::super::proof::{Key, Keys, MountRecovery, Origin, parse_proofs};
    use crate::Viewer;
    use serde_json::json;
    use std::collections::BTreeMap;
    use std::sync::Arc;

    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            z ^ (z >> 31)
        }
        fn key(&mut self) -> Key {
            let mut out = [0u8; blake3::KEY_LEN];
            for chunk in out.as_chunks_mut::<8>().0 {
                chunk.copy_from_slice(&self.next().to_le_bytes());
            }
            out
        }
        fn ident(&mut self, prefix: &str) -> String {
            format!("{prefix}_{:x}", self.next() & 0xffff)
        }
    }

    fn origin_with(page: &str, scope: &str, proof_hex: &str) -> Origin {
        let mut proofs = BTreeMap::new();
        if let Ok(hash) = blake3::Hash::from_hex(proof_hex) {
            proofs.insert(scope.to_owned(), hash);
        }
        Origin {
            page: page.to_owned(),
            proofs,
            updates: Arc::new(Vec::new()),
        }
    }

    #[test]
    fn recovery_proof_is_bound_to_the_same_sso_login() {
        let keys = Arc::new(Keys(vec![[7; 32]]));
        let signer = |id: Option<&str>, origin| {
            let viewer = Viewer::authenticated("staff").with_sso_session_id(id);
            MountRecovery::new(Some(keys.clone()), "page", "/staff", None, &viewer, origin)
                .take_signer(None)
                .unwrap()
        };
        let version = json!(123);
        let proof = signer(Some("one"), None).sign("version", &version);
        for id in [Some("two"), None, Some("one")] {
            let mut check = signer(id, Some(origin_with("page", "", &proof)));
            assert_eq!(check.verify("version", &version), id == Some("one"));
        }
    }

    #[test]
    fn recovery_proof_isolates_multiple_form_scopes_and_stays_one_shot_per_scope() {
        let keys = Arc::new(Keys(vec![[5; 32]]));
        let viewer = Viewer::anonymous();
        let mut issuer =
            MountRecovery::new(Some(keys.clone()), "page", "/dual", None, &viewer, None);
        let left_proof = issuer
            .take_signer(Some("left"))
            .unwrap()
            .sign("version", &json!(1));
        let right_proof = issuer
            .take_signer(Some("right"))
            .unwrap()
            .sign("version", &json!(1));
        assert_ne!(left_proof, right_proof);

        let encoded = format!("left={left_proof},right={right_proof}");
        let proofs = parse_proofs(&encoded);
        let mut recovery = MountRecovery::new(
            Some(keys.clone()),
            "page-next",
            "/dual",
            None,
            &viewer,
            Some(Origin {
                page: "page".to_owned(),
                proofs,
                updates: Arc::new(Vec::new()),
            }),
        );
        // 反向顺序提取仍能各自验过，且同一作用域二次提取不再带证明。
        assert!(
            recovery
                .take_signer(Some("right"))
                .unwrap()
                .verify("version", &json!(1))
        );
        assert!(
            !recovery
                .take_signer(Some("right"))
                .unwrap()
                .verify("version", &json!(1))
        );
        assert!(
            recovery
                .take_signer(Some("left"))
                .unwrap()
                .verify("version", &json!(1))
        );

        // 将 left 的证明冒充为 right 的证明必须失败。
        let forged = Origin {
            page: "page".to_owned(),
            proofs: parse_proofs(&format!("right={left_proof}")),
            updates: Arc::new(Vec::new()),
        };
        let mut forged_recovery = MountRecovery::new(
            Some(keys),
            "page-next",
            "/dual",
            None,
            &viewer,
            Some(forged),
        );
        assert!(
            !forged_recovery
                .take_signer(Some("right"))
                .unwrap()
                .verify("version", &json!(1))
        );
    }

    // 属性测试：覆盖重挂乐观锁 MAC 证明的单次消费、作用域绑定与密钥轮换（对应 fix dd61c28f5）。
    #[test]
    fn recovery_signer_enforces_binding_one_shot_and_key_rotation() {
        for case in 0..200u64 {
            let seed = 0xdd61_c28f_u64.wrapping_add(case.wrapping_mul(0x9e37_79b9));
            let mut rng = Rng(seed);
            let k_old = rng.key();
            let k_new = rng.key();
            if k_old == k_new {
                continue;
            }
            let page = rng.ident("page");
            let path = format!("/admin/{}", rng.ident("res"));
            let query = (rng.next() & 1 == 1).then(|| format!("tab={}", rng.ident("t")));
            let field = rng.ident("ver");
            let v1 = json!(rng.next() % 10_000);
            let v2 = json!((rng.next() % 10_000) + 10_001);
            let viewer = Viewer::anonymous();

            // 1. 用旧密钥签发，轮换后的 [k_new, k_old] 必须验过且仅能验一次。
            let old_keys = Arc::new(Keys(vec![k_old]));
            let mut issuer = MountRecovery::new(
                Some(old_keys),
                &page,
                &path,
                query.as_deref(),
                &viewer,
                None,
            );
            let proof = issuer.take_signer(None).unwrap().sign(&field, &v1);

            let rotated_keys = Arc::new(Keys(vec![k_new, k_old]));
            let mut verifier = MountRecovery::new(
                Some(rotated_keys.clone()),
                &page,
                &path,
                query.as_deref(),
                &viewer,
                Some(origin_with(&page, "", &proof)),
            )
            .take_signer(None)
            .unwrap();
            assert!(
                verifier.verify(&field, &v1),
                "seed={seed} valid rotated proof must pass"
            );
            assert!(
                !verifier.verify(&field, &v1),
                "seed={seed} proof must be one-shot"
            );

            // 2. 篡改版本、字段名、页面名、路径或移除旧密钥均必须失败。
            let mut wrong_ver = MountRecovery::new(
                Some(rotated_keys.clone()),
                &page,
                &path,
                query.as_deref(),
                &viewer,
                Some(origin_with(&page, "", &proof)),
            )
            .take_signer(None)
            .unwrap();
            assert!(
                !wrong_ver.verify(&field, &v2),
                "seed={seed} tampered version must fail"
            );

            let mut wrong_field = MountRecovery::new(
                Some(rotated_keys.clone()),
                &page,
                &path,
                query.as_deref(),
                &viewer,
                Some(origin_with(&page, "", &proof)),
            )
            .take_signer(None)
            .unwrap();
            assert!(
                !wrong_field.verify(&format!("{field}_x"), &v1),
                "seed={seed}"
            );

            let mut wrong_path = MountRecovery::new(
                Some(rotated_keys),
                &page,
                &format!("{path}/other"),
                query.as_deref(),
                &viewer,
                Some(origin_with(&page, "", &proof)),
            )
            .take_signer(None)
            .unwrap();
            assert!(
                !wrong_path.verify(&field, &v1),
                "seed={seed} wrong path must fail"
            );

            let mut dropped_old_key = MountRecovery::new(
                Some(Arc::new(Keys(vec![k_new]))),
                &page,
                &path,
                query.as_deref(),
                &viewer,
                Some(origin_with(&page, "", &proof)),
            )
            .take_signer(None)
            .unwrap();
            assert!(
                !dropped_old_key.verify(&field, &v1),
                "seed={seed} retired key must fail"
            );
        }
    }
}
