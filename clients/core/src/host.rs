//! 统一客户端 RPC 执行核：核对来源窗口与 Origin，按 RpcRouter 放置表本地直调 `procedure::Session::open` 或带凭据转发远程，拦截登录/登出剥离 token。

use crate::calls::Calls;
use crate::credentials::Keychain;
use crate::page::PageSessions;
use crate::snapshot::Session;
use crate::stream::LAG_LIMIT;
use kxed_core::{AppCtx, AppErr, IdempotencyKeyHeader};
use kxed_runtime::procedure::{
    self as procedure, CallMeta, CallRequest, Capabilities, Connection, Credential, Origin,
    Placement, RpcRouter, WireOutput,
};
use serde_json::Value;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, RwLock};
use std::time::Duration;

const BUNDLED_ORIGINS: [&str; 5] = [
    "tauri://localhost",
    "http://tauri.localhost",
    "https://tauri.localhost",
    "kxed-app://localhost",
    "https://app.kxed.local",
];

const MAX_NAME_BYTES: usize = 128;

/// 自研跨平台 WebView 宿主传输能力声明。
pub const WEBVIEW_CAPABILITIES: Capabilities = Capabilities {
    name: "webview",
    connection: Connection::Persistent,
    reliable: true,
    ordered: true,
    multiplex: true,
    server_push: true,
    resume: false,
};

pub struct ClientOptions {
    main_label: String,
    origins: Vec<String>,
    login: Option<String>,
    logout: Option<String>,
    lag_limit: Duration,
    capabilities: Capabilities,
}

impl Default for ClientOptions {
    fn default() -> Self {
        Self {
            main_label: "main".to_owned(),
            origins: BUNDLED_ORIGINS.map(str::to_owned).to_vec(),
            login: None,
            logout: None,
            lag_limit: LAG_LIMIT,
            capabilities: Capabilities::TAURI,
        }
    }
}

impl ClientOptions {
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn main_label(mut self, label: impl Into<String>) -> Self {
        self.main_label = label.into();
        self
    }

    #[must_use]
    pub fn origin(mut self, origin: impl Into<String>) -> Self {
        self.origins
            .push(origin.into().trim_end_matches('/').to_owned());
        self
    }

    /// 仅在 `debug_assertions` 构建下允许注入开发期前端 origin；release 构建期自动忽略以防泄漏。
    #[must_use]
    pub fn dev_origin(mut self, origin: impl Into<String>) -> Self {
        #[cfg(debug_assertions)]
        {
            self.origins
                .push(origin.into().trim_end_matches('/').to_owned());
        }
        #[cfg(not(debug_assertions))]
        {
            let _ = origin;
            tracing::warn!("ignoring dev_origin in release build");
        }
        self
    }

    #[must_use]
    pub fn login(mut self, name: impl Into<String>) -> Self {
        self.login = Some(name.into());
        self
    }

    #[must_use]
    pub fn logout(mut self, name: impl Into<String>) -> Self {
        self.logout = Some(name.into());
        self
    }

    #[must_use]
    pub fn capabilities(mut self, capabilities: Capabilities) -> Self {
        self.capabilities = capabilities;
        self
    }

    #[doc(hidden)]
    #[must_use]
    pub fn lag_limit(mut self, limit: Duration) -> Self {
        self.lag_limit = limit;
        self
    }
}

pub struct Source<'a> {
    pub label: &'a str,
    pub origin: &'a str,
}

#[derive(Clone)]
pub struct ClientHost(pub(crate) Arc<Inner>);

pub(crate) struct Inner {
    ctx: AppCtx,
    pub(crate) router: Option<Arc<RpcRouter>>,
    pub(crate) session: Option<Arc<Session>>,
    pub(crate) keychain: Keychain,
    pub(crate) calls: Calls,
    options: ClientOptions,
    local: RwLock<Option<Credential>>,
    pub(crate) token_held: AtomicBool,
    pub(crate) verified: AtomicBool,
}

impl ClientHost {
    pub fn new(ctx: &AppCtx, keychain: Keychain, options: ClientOptions) -> Result<Self, AppErr> {
        let router = ctx.state::<RpcRouter>();
        let session = ctx.state::<Session>();
        if router.is_some() && session.is_none() {
            return Err(AppErr::internal(
                "rpc.remote is set but SnapshotPlugin is not registered, so local procedures have no identity source",
            ));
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

    pub fn ctx(&self) -> &AppCtx {
        &self.0.ctx
    }

    pub fn lag_limit(&self) -> Duration {
        self.0.options.lag_limit
    }

    pub fn pages(&self) -> Option<Arc<PageSessions>> {
        self.0.ctx.state::<PageSessions>()
    }

    pub fn main_label(&self) -> &str {
        &self.0.options.main_label
    }

    pub fn remote_page(&self) -> Option<String> {
        self.0
            .router
            .as_ref()
            .filter(|router| router.is_remote_only())
            .map(|router| router.remote().to_owned())
    }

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

    pub fn admit(&self, source: &Source<'_>) -> Result<(), AppErr> {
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
        let session = procedure::Session::open(
            self.0.ctx.clone(),
            Origin::Local,
            self.credential(),
            self.0.options.capabilities,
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

pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_NAME_BYTES
        && name.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_' || byte == b'.'
        })
}
