//! 传输适配器进入契约的唯一入口：适配器只负责连接、凭据、编解码、关联与背压，取出凭据后开一个 [`Session`]，每个调用经 [`Session::call`] 或 [`Session::frames`] 走同一条流水线；授权、校验、限流、幂等与流复查都在这里。

mod events;
mod input;

use super::registry::{find_visible, plugin_builtins_active};
use super::{
    CallMeta, Caller, Credential, Frame, IdentityResolution, Origin, RpcConfig, RpcState,
    WireOutput,
};
use futures_util::stream::{BoxStream, StreamExt};
use kxed_core::access::Initiator;
use kxed_core::stream_guard::{Guarded, GuardedStream};
use kxed_core::{AppCtx, AppErr, ConfigError};
use serde::Serialize;
use serde_json::Value;
use std::sync::Arc;

/// 有没有连接：UDP 每个数据报独立，HTTP 每次调用一个请求，WS、TCP 与 Livecell 是长连接。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Connection {
    None,
    PerCall,
    Persistent,
}

/// 适配器声明自己能承载什么，[`Session`] 据此拒绝传输承载不了的调用，不静默降级。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Capabilities {
    pub name: &'static str,
    pub connection: Connection,
    /// 不丢、不重：不可靠传输只承载 `idempotent` 的调用。
    pub reliable: bool,
    pub ordered: bool,
    pub multiplex: bool,
    pub server_push: bool,
    /// 断线后能按序号续订，`delivery = reliable` 的流需要它。
    pub resume: bool,
}

impl Capabilities {
    pub const HTTP: Self = Self::reliable("http", Connection::PerCall, false, true, true);
    pub const MCP: Self = Self::reliable("mcp", Connection::PerCall, false, false, false);
    pub const JSONRPC: Self = Self::reliable("jsonrpc", Connection::PerCall, true, false, false);
    pub const GRPC: Self = Self::reliable("grpc", Connection::PerCall, true, true, false);
    pub const TAURI: Self = Self::reliable("tauri", Connection::Persistent, true, true, false);
    pub const LIVECELL: Self =
        Self::reliable("livecell", Connection::Persistent, true, true, false);
    pub const WS: Self = Self::reliable("ws", Connection::Persistent, true, true, true);
    pub const TCP: Self = Self::reliable("tcp", Connection::Persistent, true, true, true);
    pub const UDP: Self = Self {
        name: "udp",
        connection: Connection::None,
        reliable: false,
        ordered: false,
        multiplex: false,
        server_push: true,
        resume: false,
    };

    const fn reliable(
        name: &'static str,
        connection: Connection,
        multiplex: bool,
        server_push: bool,
        resume: bool,
    ) -> Self {
        Self {
            name,
            connection,
            reliable: true,
            ordered: true,
            multiplex,
            server_push,
            resume,
        }
    }
}

/// 一次调用：名字、JSON input 与传输带来的元信息。
#[derive(Clone, Debug)]
pub struct CallRequest {
    pub name: String,
    pub input: Value,
    pub meta: CallMeta,
    /// `delivery = reliable` 的订阅断线重连时，客户端已经收到的最后一个序号。
    pub resume_from: Option<u64>,
    input_omitted: bool,
    dry_run: bool,
    expected_version: Option<i64>,
}

impl CallRequest {
    pub fn new(name: impl Into<String>, input: Value) -> Self {
        Self {
            name: name.into(),
            input,
            meta: CallMeta::default(),
            resume_from: None,
            input_omitted: false,
            dry_run: false,
            expected_version: None,
        }
    }

    /// 标记调用方省略了入参（空体或缺省字段），仅此时允许对非空对象入参补 `{}`。
    #[must_use]
    pub fn with_omitted_input(mut self, omitted: bool) -> Self {
        self.input_omitted = omitted;
        self
    }

    #[must_use]
    pub fn with_meta(mut self, meta: CallMeta) -> Self {
        self.meta = meta;
        self
    }

    #[must_use]
    pub fn resume_from(mut self, seq: Option<u64>) -> Self {
        self.resume_from = seq;
        self
    }

    /// 标记本次调用在 `dry_run` 演练预览模式下执行。
    #[must_use]
    pub fn with_dry_run(mut self, dry_run: bool) -> Self {
        self.dry_run = dry_run;
        self
    }

    /// 透传调用方期望的乐观锁版本号。
    #[must_use]
    pub fn with_expected_version(mut self, version: Option<i64>) -> Self {
        self.expected_version = version;
        self
    }

    /// 读取本次调用是否请求 `dry_run` 预览。
    pub fn is_dry_run(&self) -> bool {
        self.dry_run
    }

    /// 读取本次调用携带的期望版本号。
    pub fn expected_version(&self) -> Option<i64> {
        self.expected_version
    }
}

/// 一条连接或一次请求的会话：持有来源、待核对凭据与传输能力。身份由 ctx 携带时 `credential` 为 None。
#[derive(Clone)]
pub struct Session {
    ctx: AppCtx,
    origin: Origin,
    credential: Option<Credential>,
    capabilities: Capabilities,
}

impl Session {
    /// `Origin::InProcess` 不经适配器，用 `ctx.call`。
    pub fn open(
        ctx: AppCtx,
        origin: Origin,
        credential: Option<Credential>,
        capabilities: Capabilities,
    ) -> Result<Self, AppErr> {
        if origin == Origin::InProcess {
            return Err(AppErr::wiring(
                "a transport session is Remote or Local; in-process code calls ctx.call",
            ));
        }
        Ok(Self {
            ctx,
            origin,
            credential,
            capabilities,
        })
    }

    pub fn ctx(&self) -> &AppCtx {
        &self.ctx
    }

    pub fn capabilities(&self) -> Capabilities {
        self.capabilities
    }

    /// 值或流；流已带身份复查与 drain 感知，结束原因编成最后一个 `Err`。
    pub async fn call(&self, request: CallRequest) -> Result<WireOutput, AppErr> {
        let (registration, caller) = self.prepare(&request)?;
        let input = if request.input_omitted
            && request.input.is_null()
            && input::expects_object(registration.descriptor)
        {
            Value::Object(serde_json::Map::new())
        } else {
            request.input
        };
        let events = input.clone();
        let resume_from = request.resume_from;
        match (registration.call)(self.ctx.clone(), caller, input).await? {
            WireOutput::Stream(stream) => {
                let stream = events::merge(
                    &self.ctx,
                    stream,
                    registration.descriptor,
                    &events,
                    resume_from,
                )
                .await?;
                Ok(WireOutput::Stream(self.guard(stream).await?))
            }
            value => Ok(value),
        }
    }

    /// 适配器在输入解码失败时走同一套完整入口准入（含版本、能力、身份、暴露、授权、近期认证与入口层）；准入拒绝优先于解码错误返回。
    pub async fn reject_decode_error(&self, request: CallRequest, decode_error: AppErr) -> AppErr {
        let (registration, caller) = match self.prepare(&request) {
            Ok(prepared) => prepared,
            Err(error) => return error,
        };
        let labels = super::metrics::Labels::of(&caller);
        let outcome =
            match super::auth::gate::admit(&self.ctx, &caller, registration.descriptor).await {
                Ok(_) => decode_error,
                Err(error) => error,
            };
        super::metrics::call(registration.descriptor.name, labels, Some(&outcome));
        outcome
    }

    fn prepare(
        &self,
        request: &CallRequest,
    ) -> Result<(&'static super::ProcedureRegistration, Caller), AppErr> {
        let api_version = Self::check_api_version(&self.ctx, request.meta.api_version);
        let rpc = self.ctx.state::<Arc<RpcState>>();
        let state = rpc.as_deref().map(Arc::as_ref);
        let plugin_builtins = state.map_or_else(plugin_builtins_active, RpcState::plugin_builtins);
        let Some(registration) = find_visible(&request.name, plugin_builtins) else {
            api_version?;
            return Err(AppErr::not_found());
        };
        let mut meta = request.meta.clone();
        meta.transport = self.capabilities.name;
        let caller = Caller::from_session(self.origin.clone(), self.credential.clone())
            .with_meta(meta)
            .with_dry_run(request.dry_run)
            .with_expected_version(request.expected_version);
        if let Err(error) = api_version.and_then(|()| self.carries(registration.descriptor)) {
            super::metrics::call(
                registration.descriptor.name,
                super::metrics::Labels::of(&caller),
                Some(&error),
            );
            return Err(error);
        }
        Ok((registration, caller))
    }

    /// 与 [`Session::call`] 相同，结果摊成 `item`、`error`、`done` 帧，适配器只做编码。
    pub async fn frames(&self, request: CallRequest) -> BoxStream<'static, Frame> {
        match self.call(request).await {
            Ok(output) => super::frames(output).boxed(),
            Err(error) => futures_util::stream::iter([Frame::Error(Box::new(error))]).boxed(),
        }
    }

    /// 界面预检：每个记录 key 是否放行，不执行函数体、不扣限流。
    pub async fn admit_many(&self, name: &str, keys: Vec<Value>) -> Result<Vec<bool>, AppErr> {
        super::admit_many(&self.ctx, self.caller(), name, keys).await
    }

    /// 界面预检：input 能否通过入口检查与校验，不执行函数体。
    pub async fn validate(&self, name: &str, input: Value) -> Result<(), AppErr> {
        super::validate(&self.ctx, self.caller(), name, input).await
    }

    fn caller(&self) -> Caller {
        let meta = CallMeta {
            transport: self.capabilities.name,
            ..CallMeta::default()
        };
        Caller::from_session(self.origin.clone(), self.credential.clone()).with_meta(meta)
    }

    /// 适配器在方法映射或批量预检时使用与调用相同的版本规则。
    #[doc(hidden)]
    pub fn check_api_version(ctx: &AppCtx, sent: Option<u32>) -> Result<(), AppErr> {
        if sent.is_none() {
            return Ok(());
        }
        if let Some(state) = ctx.state::<Arc<RpcState>>() {
            return state.config.check_api_version(sent);
        }
        match ctx.config::<RpcConfig>() {
            Ok(config) => config.check_api_version(sent),
            Err(ConfigError::Unavailable) => Ok(()),
            Err(error) => Err(error.into()),
        }
    }

    fn carries(&self, descriptor: &super::ProcedureDescriptor) -> Result<(), AppErr> {
        use super::Delivery;
        let lossy_only = !self.capabilities.reliable;
        let unsupported = (lossy_only && !descriptor.idempotent)
            || (descriptor.stream && !self.capabilities.server_push)
            || (descriptor.stream && lossy_only && descriptor.delivery != Delivery::Lossy)
            || (descriptor.delivery == Delivery::Reliable && !self.capabilities.resume);
        if unsupported {
            return Err(super::TRANSPORT_UNSUPPORTED.err(format!(
                "procedure `{}` cannot be carried over {}",
                descriptor.name, self.capabilities.name
            )));
        }
        Ok(())
    }

    async fn guard<T: Send + 'static>(
        &self,
        stream: BoxStream<'static, Result<T, AppErr>>,
    ) -> Result<BoxStream<'static, Result<T, AppErr>>, AppErr> {
        let guarded = match (&self.credential, self.ctx.state::<IdentityResolution>()) {
            (Some(credential), Some(resolution)) => {
                let who = resolution
                    .resolve(credential.clone(), Initiator::Server)
                    .await?;
                GuardedStream::for_identity(&self.ctx, Some(who), stream)
            }
            (Some(_), None) => GuardedStream::for_identity(&self.ctx, None, stream),
            (None, _) => GuardedStream::new(&self.ctx, stream),
        };
        Ok(guarded
            .map(|step| match step {
                Guarded::Item(item) => item,
                Guarded::End(end) => Err(end.error()),
            })
            .boxed())
    }
}
