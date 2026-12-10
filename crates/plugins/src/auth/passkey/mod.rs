//! Passkey（WebAuthn / FIDO2）领域模型、存储 Trait 契约与可选默认实现。
//!
//! 遵循 kxed 统一规范：
//! - Trait 契约优先（[`PasskeyStore`]）；
//! - 零强制占表（默认不建表，仅在显式启用 [`SqlPasskeyStore`] 时按 [`PasskeyTables`] 幂等建表）；
//! - 雪花 ID 主键（`kxed_utils::id::next_id_i64()`）；
//! - 提供内存实现 [`MemoryPasskeyStore`] 供测试与轻量场景使用。

mod config;
#[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
mod sql;
mod tables;

pub use config::{user_uuid_for_subject, PasskeyConfig, PasskeyConfigError};
#[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
#[cfg_attr(
    docsrs,
    doc(cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm"))))
)]
pub use sql::SqlPasskeyStore;
pub use tables::{PasskeyTables, DEFAULT_PASSKEYS_TABLE};

use kxed_core::auth::BoxFuture;
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::Arc;
use webauthn_rs::prelude::Passkey;

/// 单个 Passkey 名称最大字符数。
pub const MAX_PASSKEY_NAME_CHARS: usize = 64;

/// 单个账户允许绑定的 Passkey 最大数量上限。
pub const MAX_PASSKEYS_PER_SUBJECT: usize = 32;

/// Passkey 凭据持久化记录（SnowflakeId 主键）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PasskeyCredential {
    /// SnowflakeId 主键（`kxed_utils::id::next_id_i64()`）。
    pub id: i64,
    /// 所属账户主体标识（如 Fly 账户的 `user_id` 字符串）。
    pub subject: String,
    /// WebAuthn Credential ID 原始字节（全局唯一）。
    pub credential_id: Vec<u8>,
    /// 序列化的 `webauthn_rs::prelude::Passkey` JSON（含公钥、counter、backup flags 等完整校验状态）。
    pub passkey_json: String,
    /// 用户可读的设备或钥匙串名称（如 `"MacBook Pro"` / `"1Password"`）。
    pub name: String,
    /// 传输方式列表（如 `["internal", "hybrid"]`）。
    pub transports: Vec<String>,
    /// 签名计数器（防克隆检测，每次认证后同步更新）。
    pub sign_count: u32,
    /// 创建时间（UTC Unix 秒）。
    pub created_at: i64,
    /// 最近一次登录使用时间（UTC Unix 秒）。
    pub last_used_at: Option<i64>,
}

impl PasskeyCredential {
    /// 从 `webauthn_rs::prelude::Passkey` 构造新的待落库记录，自动生成 SnowflakeId。
    pub fn from_webauthn(
        subject: impl Into<String>,
        name: impl Into<String>,
        passkey: &Passkey,
        transports: Vec<String>,
        created_at: i64,
    ) -> Result<Self, PasskeyStoreError> {
        let passkey_json =
            serde_json::to_string(passkey).map_err(|_| PasskeyStoreError::InvalidInput)?;
        let credential_id = passkey.cred_id().to_vec();
        Ok(Self {
            id: kxed_utils::id::next_id_i64(),
            subject: subject.into(),
            credential_id,
            passkey_json,
            name: name.into(),
            transports,
            sign_count: 0,
            created_at,
            last_used_at: None,
        })
    }

    /// 反序列化为 `webauthn_rs::prelude::Passkey` 供验签与状态更新使用。
    pub fn to_webauthn_passkey(&self) -> Result<Passkey, PasskeyStoreError> {
        serde_json::from_str(&self.passkey_json).map_err(|_| PasskeyStoreError::CorruptRecord)
    }
}

/// Passkey 存储层错误。
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PasskeyStoreError {
    #[error("passkey credential already exists")]
    DuplicateCredential,
    #[error("passkey credential not found")]
    NotFound,
    #[error("invalid passkey credential input")]
    InvalidInput,
    #[error("stored passkey record is corrupt")]
    CorruptRecord,
    #[error("passkey store is temporarily unavailable: {0}")]
    Unavailable(String),
}

impl PasskeyStoreError {
    pub fn unavailable(message: impl Into<String>) -> Self {
        Self::Unavailable(message.into())
    }
}

/// Passkey 凭据持久化存储契约。
pub trait PasskeyStore: Send + Sync + 'static {
    /// 按账户 `subject` 列出已绑定的全部 Passkey（按 `created_at` 降序）。
    fn list_by_subject<'a>(
        &'a self,
        subject: &'a str,
    ) -> BoxFuture<'a, Result<Vec<PasskeyCredential>, PasskeyStoreError>>;

    /// 按原始 `credential_id` 字节查找 Passkey（登录验签与 discoverable 身份识别使用）。
    fn find_by_credential_id<'a>(
        &'a self,
        credential_id: &'a [u8],
    ) -> BoxFuture<'a, Result<Option<PasskeyCredential>, PasskeyStoreError>>;

    /// 持久化新注册的 Passkey；若 `credential_id` 或 `id` 重复返回 [`PasskeyStoreError::DuplicateCredential`]。
    fn save<'a>(
        &'a self,
        credential: PasskeyCredential,
    ) -> BoxFuture<'a, Result<(), PasskeyStoreError>>;

    /// 认证成功后原子更新签名计数、更新后的 `passkey_json` 与最近使用时间。
    fn touch_used<'a>(
        &'a self,
        id: i64,
        sign_count: u32,
        passkey_json: &'a str,
        last_used_at: i64,
    ) -> BoxFuture<'a, Result<(), PasskeyStoreError>>;

    /// 按主键 `id` 与归属 `subject` 删除 Passkey；返回是否实际删除了记录。
    fn delete<'a>(
        &'a self,
        id: i64,
        subject: &'a str,
    ) -> BoxFuture<'a, Result<bool, PasskeyStoreError>>;
}

/// 类型擦除的共享 [`PasskeyStore`] 句柄。
#[derive(Clone)]
pub struct SharedPasskeyStore(Arc<dyn PasskeyStore>);

impl SharedPasskeyStore {
    pub fn new(store: impl PasskeyStore) -> Self {
        Self(Arc::new(store))
    }

    pub fn from_arc(store: Arc<dyn PasskeyStore>) -> Self {
        Self(store)
    }

    pub fn list_by_subject<'a>(
        &'a self,
        subject: &'a str,
    ) -> BoxFuture<'a, Result<Vec<PasskeyCredential>, PasskeyStoreError>> {
        self.0.list_by_subject(subject)
    }

    pub fn find_by_credential_id<'a>(
        &'a self,
        credential_id: &'a [u8],
    ) -> BoxFuture<'a, Result<Option<PasskeyCredential>, PasskeyStoreError>> {
        self.0.find_by_credential_id(credential_id)
    }

    pub fn save<'a>(
        &'a self,
        credential: PasskeyCredential,
    ) -> BoxFuture<'a, Result<(), PasskeyStoreError>> {
        self.0.save(credential)
    }

    pub fn touch_used<'a>(
        &'a self,
        id: i64,
        sign_count: u32,
        passkey_json: &'a str,
        last_used_at: i64,
    ) -> BoxFuture<'a, Result<(), PasskeyStoreError>> {
        self.0.touch_used(id, sign_count, passkey_json, last_used_at)
    }

    pub fn delete<'a>(
        &'a self,
        id: i64,
        subject: &'a str,
    ) -> BoxFuture<'a, Result<bool, PasskeyStoreError>> {
        self.0.delete(id, subject)
    }
}

/// 计算 `credential_id` 的 SHA-256 十六进制摘要（用于跨 SQL 方言稳定唯一索引）。
pub(crate) fn credential_id_hash(credential_id: &[u8]) -> String {
    let digest = Sha256::digest(credential_id);
    const_hex::encode(digest)
}

/// 校验 Passkey 凭据基础字段。
pub(crate) fn validate_credential(credential: &PasskeyCredential) -> Result<(), PasskeyStoreError> {
    if credential.id <= 0
        || credential.subject.trim().is_empty()
        || credential.subject.len() > 255
        || credential.credential_id.is_empty()
        || credential.credential_id.len() > 1024
        || credential.passkey_json.is_empty()
        || !is_valid_passkey_name(&credential.name)
    {
        return Err(PasskeyStoreError::InvalidInput);
    }
    Ok(())
}

/// 校验设备/密钥名称：非空、无控制字符且不超过 [`MAX_PASSKEY_NAME_CHARS`] 个字符。
pub fn is_valid_passkey_name(name: &str) -> bool {
    let trimmed = name.trim();
    !trimmed.is_empty()
        && trimmed.chars().count() <= MAX_PASSKEY_NAME_CHARS
        && !trimmed.chars().any(char::is_control)
}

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
            items.sort_by(|a, b| b.created_at.cmp(&a.created_at).then_with(|| b.id.cmp(&a.id)));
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
