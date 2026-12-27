#[cfg(feature = "fly")]
use super::PAYLOAD_KEY;
#[cfg(feature = "fly")]
use crate::{ClientMessage, Viewer};
#[cfg(feature = "fly")]
use serde_json::Value;
#[cfg(feature = "fly")]
use std::collections::BTreeMap;
use std::sync::Arc;

pub(super) type Key = [u8; blake3::KEY_LEN];

pub(in crate::runtime) struct Keys(
    #[cfg_attr(not(feature = "fly"), allow(dead_code))] pub(super) Vec<Key>,
);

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
pub(super) fn parse_proofs(raw: &str) -> BTreeMap<String, blake3::Hash> {
    let mut proofs = BTreeMap::new();
    if raw.is_empty() {
        return proofs;
    }
    for entry in raw.split(',') {
        let Some((scope, hex)) = entry.split_once('=') else {
            return BTreeMap::new();
        };
        if !scope
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
        {
            return BTreeMap::new();
        }
        let Ok(hash) = blake3::Hash::from_hex(hex) else {
            return BTreeMap::new();
        };
        if proofs.insert(scope.to_owned(), hash).is_some() {
            return BTreeMap::new();
        }
    }
    proofs
}

#[cfg(feature = "fly")]
#[derive(Clone)]
pub(in crate::runtime) struct Origin {
    pub(super) page: String,
    pub(super) proofs: BTreeMap<String, blake3::Hash>,
    pub(super) updates: Arc<Vec<crate::ComponentUpdate>>,
}

#[cfg(feature = "fly")]
impl Origin {
    pub(in crate::runtime) fn from_message(message: &ClientMessage) -> Self {
        let proofs = message.payload[PAYLOAD_KEY]
            .as_str()
            .map(parse_proofs)
            .unwrap_or_default();
        Self {
            page: message.page.clone(),
            proofs,
            updates: Arc::new(message.updates.clone()),
        }
    }
}

#[cfg(feature = "fly")]
struct SignerContext {
    keys: Arc<Keys>,
    page: String,
    scope: Arc<[u8]>,
    origin_page: Option<String>,
    origin_proofs: BTreeMap<String, blake3::Hash>,
}

#[cfg(feature = "fly")]
pub(crate) struct MountRecovery {
    updates: Arc<Vec<crate::ComponentUpdate>>,
    signer: Option<SignerContext>,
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
        let (updates, origin_page, origin_proofs) = match origin {
            Some(old) => (old.updates, Some(old.page), old.proofs),
            None => (Arc::new(Vec::new()), None, BTreeMap::new()),
        };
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
            SignerContext {
                keys,
                page: page.to_owned(),
                scope: Arc::from(scope),
                origin_page,
                origin_proofs,
            }
        });
        Self { updates, signer }
    }

    pub(crate) fn updates_arc(&self) -> Arc<Vec<crate::ComponentUpdate>> {
        self.updates.clone()
    }

    pub(crate) fn take_signer(&mut self, form_scope: Option<&str>) -> Option<Signer> {
        let ctx = self.signer.as_mut()?;
        let form_scope = form_scope.unwrap_or("");
        let origin = ctx
            .origin_page
            .as_ref()
            .map(|page| (page.clone(), ctx.origin_proofs.remove(form_scope)));
        Some(Signer {
            keys: ctx.keys.clone(),
            page: ctx.page.clone(),
            scope: ctx.scope.clone(),
            form_scope: form_scope.to_owned(),
            origin,
        })
    }
}

#[cfg(feature = "fly")]
pub(crate) struct Signer {
    keys: Arc<Keys>,
    page: String,
    scope: Arc<[u8]>,
    form_scope: String,
    origin: Option<(String, Option<blake3::Hash>)>,
}

#[cfg(feature = "fly")]
impl Signer {
    pub(crate) fn form_scope(&self) -> &str {
        &self.form_scope
    }

    pub(crate) fn verify(&mut self, field: &str, version: &Value) -> bool {
        let Some((page, Some(proof))) = self.origin.take() else {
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
        hasher.update(b"kxed-livecell form recovery version v2\0");
        hasher.update(&self.scope);
        // 浏览器只带各表单作用域对应的版本 MAC。重挂时按作用域用数据库读到的版本验证，验不过即不能保存旧草稿。
        let input = serde_json::to_vec(&(page, self.form_scope.as_str(), field, version))
            .expect("version always serializes");
        hasher.update(&input);
        hasher.finalize()
    }
}
