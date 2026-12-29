//! Passkey 的验证接口：生成挑战与核对签名由应用注册的 [`PasskeyVerifier`] 完成，凭据、公钥与计数只取自它的结果。

use crate::identity::config::PasskeyRealmConfig;
use crate::identity::error::IdentityError;
use serde_json::Value;
use std::sync::Arc;

/// WebAuthn 注册与登录的验证器。经 `IdentityPlugin::with_passkey_verifier` 注册后，标准路由才挂载 Passkey。
///
/// `start_*` 产出的 `state_json` 由框架存在服务端，每份只交回给对应的 `finish_*` 一次。
pub trait PasskeyVerifier: Send + Sync + 'static {
    fn start_registration(
        &self,
        rp: &PasskeyRealmConfig,
        account: &PasskeyAccount,
    ) -> Result<PasskeyCeremony, IdentityError>;

    /// 核对挑战、来源与证明后，用 [`PasskeyRegistrationCheck::verified`] 给出结果；不通过必须返回错误。
    fn finish_registration(
        &self,
        rp: &PasskeyRealmConfig,
        check: &PasskeyRegistrationCheck<'_>,
    ) -> Result<VerifiedPasskeyRegistration, IdentityError>;

    /// 发起可发现凭据登录。此时还不知道是谁在登录，选项里不能带任何账号的凭据 id。
    fn start_login(&self, rp: &PasskeyRealmConfig) -> Result<PasskeyCeremony, IdentityError>;

    /// 用 `check` 里存储的公钥核对签名、挑战与来源后，用 [`PasskeyLoginCheck::verified`] 给出结果；不通过必须返回错误。
    fn finish_login(
        &self,
        rp: &PasskeyRealmConfig,
        check: &PasskeyLoginCheck<'_>,
    ) -> Result<VerifiedPasskeyLogin, IdentityError>;
}

pub type SharedPasskeyVerifier = Arc<dyn PasskeyVerifier>;

/// 要登记 Passkey 的账号。
#[derive(Clone, Debug)]
pub struct PasskeyAccount {
    pub user_id: i64,
    /// 系统的 Passkey 选择框里显示的账号名。
    pub name: String,
    pub existing_credential_ids: Vec<Vec<u8>>,
}

/// 发起一次注册或登录的产物。
#[derive(Clone, Debug)]
pub struct PasskeyCeremony {
    /// 交给浏览器 `navigator.credentials` 的选项。
    pub options: Value,
    /// 留在服务端的验证状态，含挑战。
    pub state_json: String,
}

/// 待核对的注册响应，只由框架在核销挑战之后构造。`credential` 来自浏览器，不可信。
#[non_exhaustive]
pub struct PasskeyRegistrationCheck<'a> {
    pub user_id: i64,
    pub state_json: &'a str,
    pub credential: &'a Value,
}

impl PasskeyRegistrationCheck<'_> {
    /// `passkey_json` 是验证器自己的公钥记录，登录时原样交回。
    pub fn verified(
        &self,
        credential_id: &[u8],
        passkey_json: String,
        sign_count: u32,
    ) -> VerifiedPasskeyRegistration {
        VerifiedPasskeyRegistration {
            credential_id: credential_id.to_vec(),
            passkey_json,
            sign_count,
            transports: Vec::new(),
        }
    }
}

/// 已验证的注册结果，只能经 [`PasskeyRegistrationCheck::verified`] 得到。
#[derive(Clone, Debug)]
pub struct VerifiedPasskeyRegistration {
    pub(in crate::identity) credential_id: Vec<u8>,
    pub(in crate::identity) passkey_json: String,
    pub(in crate::identity) sign_count: u32,
    pub(in crate::identity) transports: Vec<String>,
}

impl VerifiedPasskeyRegistration {
    #[must_use]
    pub fn with_transports(mut self, transports: Vec<String>) -> Self {
        self.transports = transports;
        self
    }
}

/// 待核对的登录响应，只由框架在核销挑战并找到凭据之后构造。`credential` 来自浏览器，不可信，其余字段来自存储。
#[non_exhaustive]
pub struct PasskeyLoginCheck<'a> {
    /// 凭据所属账号，响应里的 `userHandle` 要与它一致。
    pub user_id: i64,
    pub state_json: &'a str,
    pub credential: &'a Value,
    pub passkey_json: &'a str,
    pub sign_count: u32,
}

impl PasskeyLoginCheck<'_> {
    /// `sign_count` 取自已验签的 authenticatorData，`passkey_json` 是更新后的公钥记录。
    pub fn verified(&self, sign_count: u32, passkey_json: String) -> VerifiedPasskeyLogin {
        VerifiedPasskeyLogin {
            sign_count,
            passkey_json,
        }
    }
}

/// 已验证的登录断言，只能经 [`PasskeyLoginCheck::verified`] 得到。
#[derive(Clone, Debug)]
pub struct VerifiedPasskeyLogin {
    pub(in crate::identity) sign_count: u32,
    pub(in crate::identity) passkey_json: String,
}
