//! kernel 自己的扩展 trait：全部上下文共用的 [`AppCtxAccess`] 与取应用密钥句柄的 [`AppCtxCrypto`]。

use crate::auth::AuthHandle;
use crate::crypto::{
    AppKey, AppKeyRing, BlindIndexKeyRing, Crypto, Signer, Webhook, WebhookSource,
};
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

    /// 进程级后台任务排空协调句柄：统一对接 `/drain/tasks` 暂停/恢复与活跃批次计数。
    fn background_drain(&self) -> crate::plugin::BackgroundDrain {
        self.app()
            .state::<crate::plugin::BackgroundDrain>()
            .map(|drain| (*drain).clone())
            .unwrap_or_default()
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

    /// 统一授权判定与查询过滤入口（`authorize` / `inspect` / `plan_filter` / `authorize_as` / `authorize_system`）。
    fn auth(&self) -> AuthHandle<'_> {
        self.app().auth()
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

    /// 从应用密钥环按用途派生可轮换的 HMAC-SHA256 盲索引密钥环。
    fn blind_index(&self, purpose: &str) -> Result<BlindIndexKeyRing, AppErr>;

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
    fn blind_index(&self, purpose: &str) -> Result<BlindIndexKeyRing, AppErr> {
        let keyring = self.app_keyring()?;
        BlindIndexKeyRing::derive_from_app_keyring(&keyring, purpose)
            .map_err(|error| AppErr::wiring(error).with_code("app_error"))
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
