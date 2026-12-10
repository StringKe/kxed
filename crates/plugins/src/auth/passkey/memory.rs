use super::{
    credential_id_hash, validate_credential, PasskeyCredential, PasskeyStore, PasskeyStoreError,
};
use kxed_core::auth::BoxFuture;
use parking_lot::RwLock;
use std::collections::HashMap;
use std::sync::Arc;

/// 进程内内存 [`PasskeyStore`] 实现（供单元测试与本地原型使用）。
#[derive(Clone, Default)]
pub struct MemoryPasskeyStore {
    inner: Arc<RwLock<MemoryState>>,
}

#[derive(Default)]
struct MemoryState {
    by_id: HashMap<i64, PasskeyCredential>,
    by_cred_hash: HashMap<String, i64>,
}

impl MemoryPasskeyStore {
    pub fn new() -> Self {
        Self::default()
    }
}

impl PasskeyStore for MemoryPasskeyStore {
    fn list_by_subject<'a>(
        &'a self,
        subject: &'a str,
    ) -> BoxFuture<'a, Result<Vec<PasskeyCredential>, PasskeyStoreError>> {
        Box::pin(async move {
            let guard = self.inner.read();
            let mut items: Vec<PasskeyCredential> = guard
                .by_id
                .values()
                .filter(|item| item.subject == subject)
                .cloned()
                .collect();
            items.sort_by(|a, b| {
                b.created_at
                    .cmp(&a.created_at)
                    .then_with(|| b.id.cmp(&a.id))
            });
            Ok(items)
        })
    }

    fn find_by_credential_id<'a>(
        &'a self,
        credential_id: &'a [u8],
    ) -> BoxFuture<'a, Result<Option<PasskeyCredential>, PasskeyStoreError>> {
        Box::pin(async move {
            let hash = credential_id_hash(credential_id);
            let guard = self.inner.read();
            let found = guard
                .by_cred_hash
                .get(&hash)
                .and_then(|id| guard.by_id.get(id))
                .filter(|cred| cred.credential_id.as_slice() == credential_id)
                .cloned();
            Ok(found)
        })
    }

    fn save<'a>(
        &'a self,
        credential: PasskeyCredential,
    ) -> BoxFuture<'a, Result<(), PasskeyStoreError>> {
        Box::pin(async move {
            validate_credential(&credential)?;
            let hash = credential_id_hash(&credential.credential_id);
            let mut guard = self.inner.write();
            if guard.by_id.contains_key(&credential.id) || guard.by_cred_hash.contains_key(&hash) {
                return Err(PasskeyStoreError::DuplicateCredential);
            }
            guard.by_cred_hash.insert(hash, credential.id);
            guard.by_id.insert(credential.id, credential);
            Ok(())
        })
    }

    fn touch_used<'a>(
        &'a self,
        id: i64,
        sign_count: u32,
        passkey_json: &'a str,
        last_used_at: i64,
    ) -> BoxFuture<'a, Result<(), PasskeyStoreError>> {
        Box::pin(async move {
            if passkey_json.is_empty() {
                return Err(PasskeyStoreError::InvalidInput);
            }
            let mut guard = self.inner.write();
            let Some(entry) = guard.by_id.get_mut(&id) else {
                return Err(PasskeyStoreError::NotFound);
            };
            entry.sign_count = sign_count;
            entry.passkey_json = passkey_json.to_owned();
            entry.last_used_at = Some(last_used_at);
            Ok(())
        })
    }

    fn delete<'a>(
        &'a self,
        id: i64,
        subject: &'a str,
    ) -> BoxFuture<'a, Result<bool, PasskeyStoreError>> {
        Box::pin(async move {
            let mut guard = self.inner.write();
            let belongs = guard
                .by_id
                .get(&id)
                .is_some_and(|entry| entry.subject == subject);
            if !belongs {
                return Ok(false);
            }
            if let Some(removed) = guard.by_id.remove(&id) {
                let hash = credential_id_hash(&removed.credential_id);
                guard.by_cred_hash.remove(&hash);
                return Ok(true);
            }
            Ok(false)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_credential(id: i64, subject: &str, cred_id: &[u8], name: &str) -> PasskeyCredential {
        PasskeyCredential {
            id,
            subject: subject.to_owned(),
            credential_id: cred_id.to_vec(),
            passkey_json: r#"{"stub":true}"#.to_owned(),
            name: name.to_owned(),
            transports: vec!["internal".to_owned()],
            sign_count: 0,
            created_at: 1_700_000_000,
            last_used_at: None,
        }
    }

    #[tokio::test]
    async fn memory_store_crud_and_ownership() {
        let store = MemoryPasskeyStore::new();
        let cred = sample_credential(1001, "u1", b"cred-a", "MacBook");
        store.save(cred.clone()).await.unwrap();

        assert_eq!(
            store.save(cred.clone()).await,
            Err(PasskeyStoreError::DuplicateCredential)
        );
        let found = store.find_by_credential_id(b"cred-a").await.unwrap();
        assert_eq!(found, Some(cred));

        store
            .touch_used(1001, 5, r#"{"stub":true,"c":5}"#, 1_700_000_999)
            .await
            .unwrap();
        let listed = store.list_by_subject("u1").await.unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].sign_count, 5);
        assert_eq!(listed[0].last_used_at, Some(1_700_000_999));

        assert!(!store.delete(1001, "u2").await.unwrap());
        assert!(store.delete(1001, "u1").await.unwrap());
        assert!(store.list_by_subject("u1").await.unwrap().is_empty());
    }
}
