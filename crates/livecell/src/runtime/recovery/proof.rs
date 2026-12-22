#[cfg(feature = "fly")]
use super::PAYLOAD_KEY;
#[cfg(feature = "fly")]
use crate::{ClientMessage, Viewer};
#[cfg(feature = "fly")]
use serde_json::Value;
use std::sync::Arc;

type Key = [u8; blake3::KEY_LEN];

pub(in crate::runtime) struct Keys(#[cfg_attr(not(feature = "fly"), allow(dead_code))] Vec<Key>);

impl super::super::LivecellRuntime {
    /// 首把密钥负责签发，轮换前的密钥只负责验证。宿主在接收页面之前装入各节点一致的派生密钥。
    #[doc(hidden)]
    pub fn set_recovery_keys(&self, keys: Vec<[u8; 32]>) -> Result<(), &'static str> {
        if keys.is_empty() {
            return Ok(());
        }
        self.inner
            .recovery_keys
            .set(Some(Arc::new(Keys(keys))))
            .map_err(|_| "Livecell recovery keys already initialized")
    }
}

#[cfg(feature = "fly")]
impl super::super::RuntimeInner {
    pub(in crate::runtime) fn recovery_keys(&self) -> Option<Arc<Keys>> {
        self.recovery_keys
            .get_or_init(|| {
                let mut key = [0; blake3::KEY_LEN];
                getrandom::fill(&mut key).ok()?;
                Some(Arc::new(Keys(vec![key])))
            })
            .clone()
    }
}

#[cfg(feature = "fly")]
#[derive(Clone)]
pub(in crate::runtime) struct Origin {
    page: String,
    proof: Option<blake3::Hash>,
    updates: Arc<Vec<crate::ComponentUpdate>>,
}

#[cfg(feature = "fly")]
impl Origin {
    pub(in crate::runtime) fn from_message(message: &ClientMessage) -> Self {
        let proof = message.payload[PAYLOAD_KEY]
            .as_str()
            .and_then(|value| blake3::Hash::from_hex(value).ok());
        Self {
            page: message.page.clone(),
            proof,
            updates: Arc::new(message.updates.clone()),
        }
    }
}

#[cfg(feature = "fly")]
pub(crate) struct MountRecovery {
    pub(crate) updates: Arc<Vec<crate::ComponentUpdate>>,
    pub(crate) signer: Option<Signer>,
}

#[cfg(feature = "fly")]
impl MountRecovery {
    pub(in crate::runtime) fn new(
        keys: Option<Arc<Keys>>,
        page: &str,
        path: &str,
        query: Option<&str>,
        viewer: &Viewer,
        origin: Option<Origin>,
    ) -> Self {
        let updates = origin
            .as_ref()
            .map(|old| old.updates.clone())
            .unwrap_or_default();
        let signer = keys.map(|keys| {
            let mut scope = serde_json::to_vec(&(
                path,
                query,
                viewer.guard(),
                viewer.subject(),
                viewer.tenant(),
                viewer.auth_session(),
                viewer.impersonator(),
            ))
            .expect("recovery scope always serializes");
            if let Some(binding) = viewer.sso_session_binding() {
                scope.extend_from_slice(&binding);
            }
            Signer {
                keys,
                page: page.to_owned(),
                scope,
                origin,
            }
        });
        Self { updates, signer }
    }
}

#[cfg(feature = "fly")]
pub(crate) struct Signer {
    keys: Arc<Keys>,
    page: String,
    scope: Vec<u8>,
    origin: Option<Origin>,
}

#[cfg(feature = "fly")]
impl Signer {
    pub(crate) fn verify(&mut self, field: &str, version: &Value) -> bool {
        let Some(Origin {
            page,
            proof: Some(proof),
            ..
        }) = self.origin.take()
        else {
            return false;
        };
        self.keys
            .0
            .iter()
            .any(|key| proof == self.mac(key, &page, field, version))
    }

    pub(crate) fn sign(&self, field: &str, version: &Value) -> String {
        self.mac(&self.keys.0[0], &self.page, field, version)
            .to_hex()
            .to_string()
    }

    fn mac(&self, key: &Key, page: &str, field: &str, version: &Value) -> blake3::Hash {
        let mut hasher = blake3::Hasher::new_keyed(key);
        hasher.update(b"kxed-livecell form recovery version v1\0");
        hasher.update(&self.scope);
        // 浏览器只带版本的 MAC。重挂时用数据库读到的同一版本验证，验不过即不能保存旧草稿。
        let input = serde_json::to_vec(&(page, field, version)).expect("version always serializes");
        hasher.update(&input);
        hasher.finalize()
    }
}

#[cfg(test)]
mod key_tests {
    use crate::LivecellRuntime;

    #[test]
    fn set_recovery_keys_ignores_empty_and_rejects_second_install() {
        let runtime = LivecellRuntime::default();
        runtime.set_recovery_keys(Vec::new()).unwrap();
        runtime.set_recovery_keys(vec![[1; 32]]).unwrap();
        assert!(runtime.set_recovery_keys(vec![[2; 32]]).is_err());
    }
}

#[cfg(all(test, feature = "fly"))]
mod property_tests {
    use super::*;
    use serde_json::json;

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

    fn origin_with(page: &str, proof_hex: &str) -> Origin {
        Origin {
            page: page.to_owned(),
            proof: blake3::Hash::from_hex(proof_hex).ok(),
            updates: Arc::new(Vec::new()),
        }
    }

    #[test]
    fn recovery_proof_is_bound_to_the_same_sso_login() {
        let keys = Arc::new(Keys(vec![[7; 32]]));
        let signer = |id: Option<&str>, origin| {
            let viewer = Viewer::authenticated("staff").with_sso_session_id(id);
            MountRecovery::new(Some(keys.clone()), "page", "/staff", None, &viewer, origin)
                .signer
                .unwrap()
        };
        let version = json!(123);
        let proof = signer(Some("one"), None).sign("version", &version);
        for id in [Some("two"), None, Some("one")] {
            let mut check = signer(id, Some(origin_with("page", &proof)));
            assert_eq!(check.verify("version", &version), id == Some("one"));
        }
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
            let issuer = MountRecovery::new(
                Some(old_keys),
                &page,
                &path,
                query.as_deref(),
                &viewer,
                None,
            );
            let proof = issuer.signer.unwrap().sign(&field, &v1);

            let rotated_keys = Arc::new(Keys(vec![k_new, k_old]));
            let mut verifier = MountRecovery::new(
                Some(rotated_keys.clone()),
                &page,
                &path,
                query.as_deref(),
                &viewer,
                Some(origin_with(&page, &proof)),
            )
            .signer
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
                Some(origin_with(&page, &proof)),
            )
            .signer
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
                Some(origin_with(&page, &proof)),
            )
            .signer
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
                Some(origin_with(&page, &proof)),
            )
            .signer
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
                Some(origin_with(&page, &proof)),
            )
            .signer
            .unwrap();
            assert!(
                !dropped_old_key.verify(&field, &v1),
                "seed={seed} retired key must fail"
            );
        }
    }
}
