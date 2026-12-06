//! kernel 自己的扩展 trait：全部上下文共用的 [`AppCtxAccess`] 与取应用密钥句柄的 [`AppCtxCrypto`]。

use crate::access::{Decision, Grants};
use crate::crypto::{AppKey, AppKeyRing, Crypto, Signer, Webhook, WebhookSource};
use crate::{AppCtx, AppErr, CallFailure, ConfigError, ConfigSection, HttpDrainSignal, Identity};
use std::future::Future;
use std::sync::Arc;

/// 所有上下文读依赖、配置、权限判定与错误上报的唯一入口，对任何 `AsRef<AppCtx>` 生效；facade prelude 匿名引入。
/// 不用 `Deref<Target = AppCtx>`：Task 与 Resident 上下文没有 request，`identity` 等方法会静默返回空；
/// 这里只放 `require_*`、`grants*` 与判定，没有 request 时它们明确返回 401，代发起方判定用 `*_as`。
pub trait AppCtxAccess {
    /// 传给只收 `&AppCtx` 的业务辅助函数时用。
    fn app(&self) -> &AppCtx;

    fn state<T>(&self) -> Option<Arc<T>>
    where
        T: Send + Sync + 'static,
    {
        self.app().state::<T>()
    }

    /// 缺失返回 500、code `state_not_registered`，日志写出类型名与业务调用行。
    #[track_caller]
    fn require_state<T>(&self) -> Result<Arc<T>, AppErr>
    where
        T: Send + Sync + 'static,
    {
        self.app().require_state::<T>()
    }

    fn config<T>(&self) -> Result<Arc<T>, ConfigError>
    where
        T: ConfigSection,
    {
        self.app().config::<T>()
    }

    /// 本进程的配置环境，按环境区分行为时读它，不必取 `ConfigRepository` state。
    fn environment(&self) -> Result<String, ConfigError> {
        self.app().environment()
    }

    /// HTTP transport 进入 drain 的信号，SSE、long-poll 这类自定义长响应 select 它后主动结束。
    #[track_caller]
    fn http_drain_signal(&self) -> Result<Arc<HttpDrainSignal>, AppErr> {
        self.app().require_state::<HttpDrainSignal>()
    }

    /// 没有身份 401，认证存储不可用 503。WebSocket 连接上每次调用都按认证记录复查，升级后的登出与撤销返回 401。
    fn require_identity(&self) -> impl Future<Output = Result<Arc<Identity>, AppErr>> + Send {
        self.app().require_identity()
    }

    fn require_identity_of(
        &self,
        guard: impl AsRef<str> + Send,
    ) -> impl Future<Output = Result<Arc<Identity>, AppErr>> + Send {
        self.app().require_identity_of(guard)
    }

    /// primary guard 身份的角色与权限，来源是 `AuthPlugin::with_access` 注册的 `GuardAccess`。
    fn grants(&self) -> impl Future<Output = Result<Grants, AppErr>> + Send {
        self.app().grants()
    }

    fn grants_of(
        &self,
        guard: impl AsRef<str> + Send,
    ) -> impl Future<Output = Result<Grants, AppErr>> + Send {
        self.app().grants_of(guard)
    }

    /// 缺少角色 403；没有身份 401。
    fn require_role(&self, role: &str) -> impl Future<Output = Result<(), AppErr>> + Send {
        self.app().require_role(role)
    }

    fn require_permission(
        &self,
        permission: &str,
    ) -> impl Future<Output = Result<(), AppErr>> + Send {
        self.app().require_permission(permission)
    }

    /// 按 `App::policy` 登记的 Policy 判定请求身份：`Deny` 403，`NotFound` 404，`Unavailable` 503，未登记 500 `policy_not_registered`；
    /// 没有请求的上下文 401，Task 与 Resident 用 [`AppCtxAccess::authorize_as`]。
    #[track_caller]
    fn authorize<'a, R>(
        &'a self,
        action: &'a str,
        resource: &'a R,
    ) -> impl Future<Output = Result<(), AppErr>> + Send + 'a
    where
        R: Send + Sync + 'static,
    {
        self.app().authorize(action, resource)
    }

    /// `Allow` 为 true，`Deny`、`NotFound` 与没有身份为 false；依赖故障与未登记仍是错误。
    #[track_caller]
    fn can<'a, R>(
        &'a self,
        action: &'a str,
        resource: &'a R,
    ) -> impl Future<Output = Result<bool, AppErr>> + Send + 'a
    where
        R: Send + Sync + 'static,
    {
        self.app().can(action, resource)
    }

    #[track_caller]
    fn inspect<'a, R>(
        &'a self,
        action: &'a str,
        resource: &'a R,
    ) -> impl Future<Output = Result<Decision, AppErr>> + Send + 'a
    where
        R: Send + Sync + 'static,
    {
        self.app().inspect(action, resource)
    }

    /// 代 `who` 判定，响应映射同 [`AppCtxAccess::authorize`]；Task 与 Resident 传发起方经 `Identity::for_task` 放进 payload 的 `TaskIdentity`（按 `&Identity` 解引用，认证会话不随之写出），判定时不复查登出与撤销。
    #[track_caller]
    fn authorize_as<'a, R>(
        &'a self,
        who: &'a Identity,
        action: &'a str,
        resource: &'a R,
    ) -> impl Future<Output = Result<(), AppErr>> + Send + 'a
    where
        R: Send + Sync + 'static,
    {
        self.app().authorize_as(who, action, resource)
    }

    #[track_caller]
    fn can_as<'a, R>(
        &'a self,
        who: &'a Identity,
        action: &'a str,
        resource: &'a R,
    ) -> impl Future<Output = Result<bool, AppErr>> + Send + 'a
    where
        R: Send + Sync + 'static,
    {
        self.app().can_as(who, action, resource)
    }

    #[track_caller]
    fn inspect_as<'a, R>(
        &'a self,
        who: &'a Identity,
        action: &'a str,
        resource: &'a R,
    ) -> impl Future<Output = Result<Decision, AppErr>> + Send + 'a
    where
        R: Send + Sync + 'static,
    {
        self.app().inspect_as(who, action, resource)
    }

    /// 上报业务自己处理掉的失败，见 [`AppCtx::report`]。
    #[track_caller]
    fn report<E>(&self, error: &E)
    where
        E: CallFailure + ?Sized,
    {
        self.app().report(error);
    }
}

impl<C> AppCtxAccess for C
where
    C: AsRef<AppCtx> + ?Sized,
{
    fn app(&self) -> &AppCtx {
        self.as_ref()
    }
}

/// 任何上下文都能取 [`Crypto`] 与 [`Signer`]；facade prelude 匿名引入。
/// `app.key` 未配置时返回 500、code `app_key_missing`，不退化成明文或不签名。
pub trait AppCtxCrypto {
    /// 读取当前生效的应用主密钥（`app.key`）。
    fn app_key(&self) -> Result<AppKey, AppErr>;

    /// 读取应用密钥环（`app.key` 与 `app.previous_keys`）。
    fn app_keyring(&self) -> Result<AppKeyRing, AppErr>;

    fn crypto(&self) -> Result<Crypto, AppErr>;

    fn signer(&self) -> Result<Signer, AppErr>;

    /// 来源 `S` 的验签与签名句柄，签名格式取 `S::SCHEME`，密钥按配置 `webhooks.<S::NAME>`。
    fn webhook<S: WebhookSource>(&self) -> Result<Webhook, AppErr>;

    /// 使用已加载的 `app.key` 加密敏感字段，输出 `kxed:v1:...`。
    fn encrypt_secret(&self, plaintext: &str) -> Result<String, AppErr>;

    /// 使用 `app.key`（含 `app.previous_keys`）解密 `kxed:v1:...` 字段密文。
    fn decrypt_secret(&self, ciphertext: &str) -> Result<String, AppErr>;

    /// 带 AAD 加密敏感字段，输出 `kxed:v1:...`。
    fn encrypt_secret_with_aad(&self, plaintext: &str, aad: &[u8]) -> Result<String, AppErr>;

    /// 带 AAD 解密 `kxed:v1:...` 字段密文（支持 `app.previous_keys` 轮换）。
    fn decrypt_secret_with_aad(&self, ciphertext: &str, aad: &[u8]) -> Result<String, AppErr>;
}

impl<C> AppCtxCrypto for C
where
    C: AsRef<AppCtx> + ?Sized,
{
    #[track_caller]
    fn app_key(&self) -> Result<AppKey, AppErr> {
        self.as_ref().app_key()
    }

    #[track_caller]
    fn app_keyring(&self) -> Result<AppKeyRing, AppErr> {
        self.as_ref().app_keyring()
    }

    #[track_caller]
    fn crypto(&self) -> Result<Crypto, AppErr> {
        crate::crypto::crypto_of(self.as_ref())
    }

    #[track_caller]
    fn signer(&self) -> Result<Signer, AppErr> {
        crate::crypto::signer_of(self.as_ref())
    }

    fn webhook<S: WebhookSource>(&self) -> Result<Webhook, AppErr> {
        crate::crypto::webhook_of::<S>(self.as_ref())
    }

    #[track_caller]
    fn encrypt_secret(&self, plaintext: &str) -> Result<String, AppErr> {
        Ok(self.crypto()?.encrypt_secret(plaintext)?)
    }

    #[track_caller]
    fn decrypt_secret(&self, ciphertext: &str) -> Result<String, AppErr> {
        Ok(self.crypto()?.decrypt_secret(ciphertext)?)
    }

    #[track_caller]
    fn encrypt_secret_with_aad(&self, plaintext: &str, aad: &[u8]) -> Result<String, AppErr> {
        Ok(self.crypto()?.encrypt_secret_with_aad(plaintext, aad)?)
    }

    #[track_caller]
    fn decrypt_secret_with_aad(&self, ciphertext: &str, aad: &[u8]) -> Result<String, AppErr> {
        Ok(self.crypto()?.decrypt_secret_with_aad(ciphertext, aad)?)
    }
}
