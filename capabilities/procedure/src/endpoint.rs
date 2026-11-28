//! 传输适配器进入契约的唯一入口：适配器只负责连接、凭据、编解码、关联与背压，取出凭据后开一个 [`Session`]，每个调用经 [`Session::call`] 或 [`Session::frames`] 走同一条流水线；授权、校验、限流、幂等与流复查都在这里。

use super::{find, CallMeta, Caller, Credential, Frame, IdentityResolution, Origin, WireOutput};
use futures_util::stream::{BoxStream, StreamExt};
use kxed_core::access::Initiator;
use kxed_core::stream_guard::{Guarded, GuardedStream};
use kxed_core::{AppCtx, AppErr, StatusCode};
use serde::Serialize;
use serde_json::Value;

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
    pub const HTTP: Self = Self::reliable("http", Connection::PerCall, false, true, false);
    pub const MCP: Self = Self::reliable("mcp", Connection::PerCall, false, false, false);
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
}

impl CallRequest {
    pub fn new(name: impl Into<String>, input: Value) -> Self {
        Self {
            name: name.into(),
            input,
            meta: CallMeta::default(),
            resume_from: None,
        }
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
        let registration = find(&request.name)
            .filter(|registration| !registration.descriptor.internal)
            .ok_or_else(AppErr::not_found)?;
        let mut meta = request.meta;
        meta.transport = self.capabilities.name;
        let caller =
            Caller::from_session(self.origin.clone(), self.credential.clone()).with_meta(meta);
        if let Err(error) = self.carries(registration.descriptor) {
            super::metrics::call(
                registration.descriptor.name,
                super::metrics::Labels::of(&caller),
                Some(&error),
            );
            return Err(error);
        }
        let events = request.input.clone();
        let resume_from = request.resume_from;
        match (registration.call)(self.ctx.clone(), caller, request.input).await? {
            WireOutput::Stream(stream) => {
                let stream = self
                    .with_events(stream, registration.descriptor, &events, resume_from)
                    .await?;
                Ok(WireOutput::Stream(self.guard(stream).await?))
            }
            value => Ok(value),
        }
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
        Caller::from_session(self.origin.clone(), self.credential.clone())
    }

    /// 带 `topic` 声明的订阅把函数体流与该 topic 上的事件合成一条流；事件名由契约给出，投递由宿主总线完成。
    /// 带 `snapshot` 子句时，订阅建立后读一次快照，作为合成的流的第一帧。
    /// `delivery = reliable` 时先订阅实时事件、再补发 `resume_from` 之后的序号，补发在前、实时在后，按序号去重。
    async fn with_events(
        &self,
        body: BoxStream<'static, Result<super::WireItem, AppErr>>,
        descriptor: &super::ProcedureDescriptor,
        input: &Value,
        resume_from: Option<u64>,
    ) -> Result<BoxStream<'static, Result<super::WireItem, AppErr>>, AppErr> {
        use super::Delivery;
        let mut stream = body;
        if let Some(declaration) = &descriptor.event {
            let topic = super::topic::topic_of(declaration, input)?;
            let Some(bus) = self.ctx.state::<super::SharedTopicBus>() else {
                return Err(AppErr::wiring(
                    "a subscription with `topic` needs a TopicBus; the host registers one in build",
                ));
            };
            let name = (declaration.name)().into_owned();
            let live = bus
                .inner()
                .subscribe(self.ctx.clone(), topic.clone())
                .await?;
            let reliable = descriptor.delivery == Delivery::Reliable;
            let mut after = 0u64;
            let mut prefix = Vec::new();
            if reliable {
                let Some(push) = self.ctx.state::<super::SharedReliablePush>() else {
                    return Err(AppErr::wiring(
                        "delivery = reliable needs kxed-plugin-reliable-push; register ReliablePushPlugin",
                    ));
                };
                if let Some(from) = resume_from {
                    let replay = push
                        .inner()
                        .replay(
                            self.ctx.clone(),
                            topic.clone(),
                            from,
                            super::topic::REPLAY_LIMIT,
                        )
                        .await?;
                    if replay.lagged {
                        return Err(AppErr::new(
                            StatusCode::SERVICE_UNAVAILABLE,
                            format!("topic `{topic}` fell behind its retention window"),
                        )
                        .with_code(super::topic::TOPIC_LAGGED));
                    }
                    for event in replay.events {
                        after = after.max(event.seq);
                        if event.name == name {
                            prefix.push(Ok(super::WireItem {
                                value: event.payload,
                                seq: event.seq,
                            }));
                        }
                    }
                }
            }
            let events = live.filter_map(move |item| {
                let name = name.clone();
                async move {
                    match item {
                        Ok(event) if event.name == name && (!reliable || event.seq > after) => {
                            Some(Ok(super::WireItem {
                                value: event.payload,
                                seq: event.seq,
                            }))
                        }
                        Ok(_) => None,
                        Err(error) => Some(Err(error)),
                    }
                }
            });
            stream = futures_util::stream::iter(prefix)
                .chain(futures_util::stream::select(stream, events))
                .boxed();
        }
        if let Some(read) = descriptor.snapshot {
            let snapshot = read(self.ctx.clone()).await?;
            stream = futures_util::stream::once(async move {
                Ok(super::WireItem {
                    value: snapshot,
                    seq: 0,
                })
            })
            .chain(stream)
            .boxed();
        }
        Ok(stream)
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
