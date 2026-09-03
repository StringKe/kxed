//! owner 侧入站处理：把 KIND_LIVEWIRE 的 segmented ask 翻译成 engine 调用并回 LwReply。

use super::stage::{inline_or_stream, StreamStage};
use super::wire::{
    ForwardWireError, LwHeader, LwMessage, LwOp, LwRender, LwReply, LwUploadAuth, LwUploadCommit,
    LwUploadCredentials,
};
use crate::plugin::PluginId;
use crate::plugins::livewire::errors;
use crate::runtime::metrics::livewire::{ForwardOp, ForwardOutcome, LivewireMetrics};
use bytes::Bytes;
use kxed_fabric::{AskHandlerError, EnvelopeParts, ReplyParts};
use kxed_livewire::{
    ClientKind, Layout, LivewireRuntime, MountError, RuntimeError, UploadCredentials,
};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Instant;

pub(crate) type InboxFuture =
    Pin<Box<dyn Future<Output = Result<ReplyParts, AskHandlerError>> + Send>>;

/// build 期由 mailbox 装配从 plugin state 读出：kind 29 的 ask_parts 路由
/// 只在 forward 开启时注册，N=1 不进这张表。
pub(crate) struct LivewireInbound {
    runtime: Arc<LivewireRuntime>,
    layout: Layout,
    stage: Arc<StreamStage>,
    metrics: Arc<LivewireMetrics>,
}

impl LivewireInbound {
    pub(crate) fn new(
        runtime: Arc<LivewireRuntime>,
        layout: Layout,
        stage: Arc<StreamStage>,
        metrics: Arc<LivewireMetrics>,
    ) -> Self {
        Self {
            runtime,
            layout,
            stage,
            metrics,
        }
    }

    pub(crate) fn owner_id() -> PluginId {
        PluginId::of::<crate::plugins::livewire::LivewirePlugin>()
    }

    pub(crate) fn on_ask_parts(self: Arc<Self>, parts: EnvelopeParts) -> InboxFuture {
        Box::pin(async move { self.handle(parts).await })
    }

    async fn handle(self: Arc<Self>, parts: EnvelopeParts) -> Result<ReplyParts, AskHandlerError> {
        let header = LwHeader::decode(parts.metadata()).map_err(|error| {
            AskHandlerError::from(Bytes::from_static(error.message().as_bytes()))
        })?;
        let payload = parts.envelope().payload.clone();
        let op = header.op;
        let started = Instant::now();
        let outcome: Result<(LwReply, Bytes), InboundFailure> = match op {
            LwOp::Render => self.render(&header, &payload).await,
            LwOp::Message => self.message(&header, &payload).await,
            LwOp::UploadAuth => self.upload_auth(&header, &payload).await,
            LwOp::UploadCommit => self.upload_commit(&header, &payload).await,
            LwOp::Fetch { stream, index } => self.fetch(stream, index).await,
        };
        self.metrics
            .record_forward(owner_op(op), owner_outcome(&outcome));
        self.metrics
            .record_forward_micros(owner_op(op), started.elapsed().as_micros() as u64);
        let (reply, body) = outcome.unwrap_or_else(|error| (LwReply::from(error), Bytes::new()));
        let metadata = reply
            .encode()
            .map_err(|_| AskHandlerError::from(Bytes::from_static(b"livewire reply encode")))?;
        ReplyParts::segmented(metadata, body)
            .map_err(|_| AskHandlerError::from(Bytes::from_static(b"livewire reply too large")))
    }

    async fn fetch(&self, stream: u64, index: u32) -> Result<(LwReply, Bytes), InboundFailure> {
        match self.stage.fetch(stream, index) {
            Some(chunk) => Ok((
                LwReply::Inline {
                    http_status: 200,
                    session: None,
                },
                chunk,
            )),
            None => Err(InboundFailure::StreamGone),
        }
    }

    async fn render(
        &self,
        header: &LwHeader,
        payload: &[u8],
    ) -> Result<(LwReply, Bytes), InboundFailure> {
        let request: LwRender =
            serde_json::from_slice(payload).map_err(|_| InboundFailure::Payload)?;
        let viewer = header.viewer();
        let mounted = match request.session.as_deref() {
            Some(session) => match self
                .runtime
                .mount_in_session(
                    &request.path,
                    request.query.as_deref(),
                    viewer.clone(),
                    Some(session),
                )
                .await
            {
                Ok(mounted) => mounted,
                Err(MountError::SessionUnauthorized | MountError::SessionUnavailable) => {
                    self.runtime
                        .mount(&request.path, request.query.as_deref(), viewer.clone())
                        .await?
                }
                Err(error) => return Err(InboundFailure::Mount(error)),
            },
            None => {
                self.runtime
                    .mount(&request.path, request.query.as_deref(), viewer.clone())
                    .await?
            }
        };
        let session_changed = (request.session.as_deref() != Some(mounted.session.as_str()))
            .then_some(mounted.session.clone());
        let page = mounted.page.clone();
        let document = self
            .layout
            .document(&request.path, &mounted)
            .to_html()
            .map_err(|_| InboundFailure::Document)?;
        if let Err(error) = self.runtime.check_document_html(&document) {
            let _ = self.runtime.drop_page(&page).await;
            return Err(InboundFailure::Runtime(error));
        }
        inline_or_stream(200, session_changed, Bytes::from(document), &self.stage)
            .map_err(InboundFailure::from)
    }

    async fn message(
        &self,
        header: &LwHeader,
        payload: &[u8],
    ) -> Result<(LwReply, Bytes), InboundFailure> {
        let request: LwMessage =
            serde_json::from_slice(payload).map_err(|_| InboundFailure::Payload)?;
        let viewer = header.viewer();
        let message = self
            .runtime
            .decode_message(request.body.get().as_bytes())
            .map_err(|_| InboundFailure::Runtime(RuntimeError::InvalidMessage))?;
        if message.kind == ClientKind::Remount {
            let remounted = self
                .runtime
                .remount(message, &viewer, request.session.as_deref())
                .await?;
            let session = remounted.session_changed.then_some(remounted.session);
            let body = self
                .runtime
                .encode_response(&remounted.response)
                .map_err(InboundFailure::Runtime)?;
            return Ok((
                LwReply::Inline {
                    http_status: 200,
                    session,
                },
                Bytes::from(body),
            ));
        }
        let response = self.runtime.handle(message, &viewer).await?;
        let body = self
            .runtime
            .encode_response(&response)
            .map_err(InboundFailure::Runtime)?;
        Ok((
            LwReply::Inline {
                http_status: 200,
                session: None,
            },
            Bytes::from(body),
        ))
    }

    async fn upload_auth(
        &self,
        header: &LwHeader,
        payload: &[u8],
    ) -> Result<(LwReply, Bytes), InboundFailure> {
        let request: LwUploadAuth =
            serde_json::from_slice(payload).map_err(|_| InboundFailure::Payload)?;
        let viewer = header.viewer();
        let credentials = UploadCredentials::from(request.credentials);
        let ticket = self
            .runtime
            .upload_authorize(&credentials, &viewer, request.size)
            .await?;
        let body = serde_json::to_vec(&serde_json::json!({ "ticket": ticket }))
            .map_err(|_| InboundFailure::Payload)?;
        Ok((
            LwReply::Inline {
                http_status: 200,
                session: None,
            },
            Bytes::from(body),
        ))
    }

    async fn upload_commit(
        &self,
        header: &LwHeader,
        payload: &[u8],
    ) -> Result<(LwReply, Bytes), InboundFailure> {
        let request: LwUploadCommit =
            serde_json::from_slice(payload).map_err(|_| InboundFailure::Payload)?;
        let viewer = header.viewer();
        self.runtime
            .upload_commit(request.ticket, &request.uploaded, &viewer)
            .await?;
        Ok((
            LwReply::Inline {
                http_status: 200,
                session: None,
            },
            Bytes::new(),
        ))
    }
}

impl From<LwUploadCredentials> for UploadCredentials {
    fn from(value: LwUploadCredentials) -> Self {
        Self {
            page: value.page,
            connection: value.connection,
            csrf: value.csrf,
            revision: value.revision,
            field: value.field,
            name: value.name,
            content_type: value.content_type,
        }
    }
}

impl ForwardWireError {
    pub(crate) fn message(self) -> &'static str {
        match self {
            ForwardWireError::HeaderTooLarge => "livewire header too large",
            ForwardWireError::ReplyTooLarge => "livewire reply too large",
            ForwardWireError::Payload => "livewire payload invalid",
        }
    }
}

pub(crate) enum InboundFailure {
    Mount(MountError),
    Runtime(RuntimeError),
    Wire,
    Document,
    StreamGone,
    Payload,
}

impl From<MountError> for InboundFailure {
    fn from(error: MountError) -> Self {
        InboundFailure::Mount(error)
    }
}

impl From<RuntimeError> for InboundFailure {
    fn from(error: RuntimeError) -> Self {
        InboundFailure::Runtime(error)
    }
}

impl From<ForwardWireError> for InboundFailure {
    fn from(_: ForwardWireError) -> Self {
        InboundFailure::Wire
    }
}

impl From<InboundFailure> for LwReply {
    fn from(error: InboundFailure) -> Self {
        match error {
            InboundFailure::Mount(ref mount) => mount_reply(mount),
            InboundFailure::Runtime(ref runtime) => runtime_reply(runtime),
            InboundFailure::Document | InboundFailure::Payload => LwReply::Inline {
                http_status: 500,
                session: None,
            },
            InboundFailure::Wire | InboundFailure::StreamGone => LwReply::Busy,
        }
    }
}

fn mount_reply(error: &MountError) -> LwReply {
    match error {
        MountError::Capacity | MountError::Addressing => LwReply::Busy,
        MountError::Draining => LwReply::Draining,
        _ => LwReply::Inline {
            http_status: errors::mount_status(error).as_u16(),
            session: None,
        },
    }
}

fn runtime_reply(error: &RuntimeError) -> LwReply {
    match error {
        RuntimeError::PageNotFound | RuntimeError::SessionNotFound => LwReply::Missing,
        RuntimeError::UploadUnavailable | RuntimeError::Addressing => LwReply::Busy,
        _ => LwReply::Inline {
            http_status: errors::runtime_status(error).as_u16(),
            session: None,
        },
    }
}

fn owner_op(op: LwOp) -> ForwardOp {
    match op {
        LwOp::Render => ForwardOp::Render,
        LwOp::Message => ForwardOp::Message,
        LwOp::UploadAuth => ForwardOp::UploadAuth,
        LwOp::UploadCommit => ForwardOp::UploadCommit,
        LwOp::Fetch { .. } => ForwardOp::Fetch,
    }
}

fn owner_outcome(outcome: &Result<(LwReply, Bytes), InboundFailure>) -> ForwardOutcome {
    match outcome {
        Ok((LwReply::Missing, _)) => ForwardOutcome::Missing,
        Ok((LwReply::Draining, _)) => ForwardOutcome::Draining,
        Ok((LwReply::Busy, _)) => ForwardOutcome::Busy,
        Ok(_) => ForwardOutcome::Ok,
        Err(_) => ForwardOutcome::Busy,
    }
}
