use super::PAYLOAD_KEY;
use crate::{ClientMessage, Viewer};
use serde_json::Value;
use std::sync::Arc;

type Key = [u8; blake3::KEY_LEN];

pub(in crate::runtime) struct Keys(Vec<Key>);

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

#[derive(Clone)]
pub(in crate::runtime) struct Origin {
    page: String,
    proof: Option<blake3::Hash>,
    updates: Arc<Vec<crate::ComponentUpdate>>,
}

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

pub(crate) struct MountRecovery {
    pub(crate) updates: Arc<Vec<crate::ComponentUpdate>>,
    pub(crate) signer: Option<Signer>,
}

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
        let signer = keys.map(|keys| Signer {
            keys,
            page: page.to_owned(),
            scope: serde_json::to_vec(&(
                path,
                query,
                viewer.guard(),
                viewer.subject(),
                viewer.tenant(),
                viewer.auth_session(),
                viewer.impersonator(),
            ))
            .expect("recovery scope always serializes"),
            origin,
        });
        Self { updates, signer }
    }
}

pub(crate) struct Signer {
    keys: Arc<Keys>,
    page: String,
    scope: Vec<u8>,
    origin: Option<Origin>,
}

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
