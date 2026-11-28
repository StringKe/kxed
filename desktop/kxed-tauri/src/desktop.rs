//! IPC 调用的执行：核对来源窗口，按放置表本机执行或带 token 转发远程，登录登出在这里截住，token 不回到页面。

use crate::calls::Calls;
use crate::keychain::Keychain;
use crate::page::PageSessions;
use crate::snapshot::Session;
use crate::stream::LAG_LIMIT;
use kxed_core::{AppCtx, AppErr, IdempotencyKeyHeader};
use kxed_runtime::procedure::{
    self as procedure, CallMeta, CallRequest, Capabilities, Credential, Origin, Placement,
    RpcRouter, WireOutput,
};
use serde_json::Value;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, RwLock};
use std::time::Duration;

/// 打包前端在各平台上的 origin；开发期的 dev server 用 [`DesktopOptions::dev_origin`] 追加。
const BUNDLED_ORIGINS: [&str; 3] = [
    "tauri://localhost",
    "http://tauri.localhost",
    "https://tauri.localhost",
];

const MAX_NAME_BYTES: usize = 128;

pub struct DesktopOptions {
    main_label: String,
    origins: Vec<String>,
    login: Option<String>,
    logout: Option<String>,
    lag_limit: Duration,
}

impl Default for DesktopOptions {
    fn default() -> Self {
        Self {
            main_label: "main".to_owned(),
            origins: BUNDLED_ORIGINS.map(str::to_owned).to_vec(),
            login: None,
            logout: None,
            lag_limit: LAG_LIMIT,
        }
    }
}

impl DesktopOptions {
    pub fn new() -> Self {
        Self::default()
    }

    /// 只有这个 label 的窗口能调用；其他窗口与外部页面一律 403。
    #[must_use]
    pub fn main_label(mut self, label: impl Into<String>) -> Self {
        self.main_label = label.into();
        self
    }

    /// `tauri dev` 时页面来自 dev server，例如 `http://localhost:5173`。
    #[must_use]
    pub fn dev_origin(mut self, origin: impl Into<String>) -> Self {
        self.origins
            .push(origin.into().trim_end_matches('/').to_owned());
        self
    }

    /// 远程的登录 procedure：返回值里的 `token` 写进钥匙串，页面只拿到去掉 `token` 的其余字段。
    #[must_use]
    pub fn login(mut self, name: impl Into<String>) -> Self {
        self.login = Some(name.into());
        self
    }

    /// 远程的撤销 procedure：先撤销再删本地 token。
    #[must_use]
    pub fn logout(mut self, name: impl Into<String>) -> Self {
        self.logout = Some(name.into());
        self
    }

    /// 只给测试缩短 [`LAG_LIMIT`]；生产路径固定 30 秒，不是配置项。
    #[doc(hidden)]
    #[must_use]
    pub fn lag_limit(mut self, limit: Duration) -> Self {
        self.lag_limit = limit;
        self
    }
}

/// 调用来自哪个 webview：label 与当前页面 URL 的 origin。
pub struct Source<'a> {
    pub label: &'a str,
    pub origin: &'a str,
}

#[derive(Clone)]
pub struct Desktop(pub(crate) Arc<Inner>);

pub(crate) struct Inner {
    ctx: AppCtx,
    pub(crate) router: Option<Arc<RpcRouter>>,
    pub(crate) session: Option<Arc<Session>>,
    pub(crate) keychain: Keychain,
    pub(crate) calls: Calls,
    options: DesktopOptions,
    local: RwLock<Option<Credential>>,
    /// 路由器里有登录 token：周期复查据此决定要不要取远程快照。
    pub(crate) token_held: AtomicBool,
    /// 本次登录的放置冲突校验是否已经做过；离线启动时为 false，首次连通后补做。
    pub(crate) verified: AtomicBool,
}

impl Desktop {
    /// `ctx` 是嵌入 kxed 的上下文。配置了 `rpc.remote` 时必须同时装 [`crate::SnapshotPlugin`]。
    pub fn new(ctx: &AppCtx, keychain: Keychain, options: DesktopOptions) -> Result<Self, AppErr> {
        let router = ctx.state::<RpcRouter>();
        let session = ctx.state::<Session>();
        if router.is_some() && session.is_none() {
            return Err(AppErr::internal("rpc.remote is set but SnapshotPlugin is not registered, so local procedures have no identity source"));
        }
        Ok(Self(Arc::new(Inner {
            ctx: ctx.clone(),
            router,
            session,
            keychain,
            calls: Calls::default(),
            options,
            local: RwLock::new(None),
            token_held: AtomicBool::new(false),
            verified: AtomicBool::new(false),
        })))
    }

    pub(crate) fn lag_limit(&self) -> Duration {
        self.0.options.lag_limit
    }

    /// 混合模式下 sd 页面的句柄表；纯本机模式没有。
    pub fn pages(&self) -> Option<Arc<PageSessions>> {
        self.0.ctx.state::<PageSessions>()
    }

    pub fn main_label(&self) -> &str {
        &self.0.options.main_label
    }

    /// 纯远程模式（配置了 `rpc.remote` 且没有 `rpc.local` 前缀）下 sd 窗口加载的地址：直接是远程的页面，不经本机嵌入的 kxed。
    pub fn remote_page(&self) -> Option<String> {
        self.0
            .router
            .as_ref()
            .filter(|router| router.is_remote_only())
            .map(|router| router.remote().to_owned())
    }

    /// 纯本机模式下由应用在本机登录后写入，凭据仍经 `AuthPlugin` 的认证存储核对。
    pub fn set_local_credential(&self, credential: Option<Credential>) {
        *self
            .0
            .local
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = credential;
    }

    fn credential(&self) -> Option<Credential> {
        match &self.0.session {
            Some(session) => session.credential(),
            None => self
                .0
                .local
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone(),
        }
    }

    fn admit(&self, source: &Source<'_>) -> Result<(), AppErr> {
        let origin = source.origin.trim_end_matches('/');
        if source.label == self.0.options.main_label
            && self
                .0
                .options
                .origins
                .iter()
                .any(|allowed| allowed == origin)
        {
            Ok(())
        } else {
            Err(AppErr::forbidden())
        }
    }

    /// 一次调用：值或流。页面送来的 input 原样交给 procedure，身份只取自本进程保管的凭据。
    /// `idempotency_key` 是页面给 task 位置的 `Idempotency-Key`：本机执行交给 `Caller`，转发远程原样带上。
    /// 本机执行不限流，只有转发到远程的调用由远程按自己的规则限流。
    pub async fn call(
        &self,
        source: &Source<'_>,
        name: &str,
        input: Value,
        idempotency_key: Option<&str>,
    ) -> Result<WireOutput, AppErr> {
        self.call_confirmed(source, name, input, idempotency_key, None)
            .await
    }

    pub async fn call_confirmed(
        &self,
        source: &Source<'_>,
        name: &str,
        input: Value,
        idempotency_key: Option<&str>,
        confirmation: Option<&str>,
    ) -> Result<WireOutput, AppErr> {
        self.admit(source)?;
        if !valid_name(name) {
            return Err(AppErr::not_found());
        }
        let key = idempotency_key
            .map(IdempotencyKeyHeader::check_client_key)
            .transpose()?;
        if let Some(router) = &self.0.router {
            if self.0.options.login.as_deref() == Some(name) {
                return self
                    .sign_in(router, name, input)
                    .await
                    .map(WireOutput::Value);
            }
            if self.0.options.logout.as_deref() == Some(name) {
                return self.sign_out(router, name).await.map(WireOutput::Value);
            }
            if router.placement(name) == Placement::Remote {
                return self.forward(router, name, input, key, confirmation).await;
            }
        }
        // 本机流与 `/_rpc` 的 SSE 由同一个 `Session` 加复查：登出、撤销、闲置到期与 drain 时发 `error` 帧后结束。
        let session = procedure::Session::open(
            self.0.ctx.clone(),
            Origin::Local,
            self.credential(),
            Capabilities::TAURI,
        )?;
        let meta = CallMeta {
            idempotency_key: key.map(Into::into),
            confirmation: confirmation.map(Into::into),
            ..CallMeta::default()
        };
        session
            .call(CallRequest::new(name, input).with_meta(meta))
            .await
    }
}

/// 与 `/_rpc/{name}` 同一个字符集，名字原样拼进转发路径前先挡住路径分隔与编码字符。
fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_NAME_BYTES
        && name.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_' || byte == b'.'
        })
}
