//! owner 侧入站处理：把会话 kind 的分段 ask 翻译成 engine 调用并回 LwReply。

use super::attach::LivewireAttachments;
use super::failure::{error_body, owner_outcome, InboundFailure};
use super::stage::{inline_or_stream, StreamStage};
use super::wire::{
    LwHeader, LwMessage, LwOp, LwRender, LwReply, LwUploadAuth, LwUploadCommit, LwUploadCredentials,
};
use crate::mesh::{MeshHandlerError, MeshInbound, MeshReply, OwnerId};
use crate::metrics::{ForwardOp, LivewireMetrics};
use bytes::Bytes;
use kxed_core::plugin::PluginId;
use kxed_livewire::{
    ClientKind, Layout, LivewireRuntime, MountError, RuntimeError, UploadCredentials,
};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Instant;

pub type InboxFuture = Pin<Box<dyn Future<Output = Result<MeshReply, MeshHandlerError>> + Send>>;

/// build 期由 host 的 mesh 装配从 plugin state 读出：会话 kind 的 ask 路由
/// 只在 forward 开启时注册，N=1 不进这张表。
pub struct LivewireInbound {
    runtime: Arc<LivewireRuntime>,
    layout: Layout,
    stage: Arc<StreamStage>,
    metrics: Arc<LivewireMetrics>,
    attach: Arc<LivewireAttachments>,
}

impl LivewireInbound {
    pub(crate) fn new(
        runtime: Arc<LivewireRuntime>,
        layout: Layout,
        stage: Arc<StreamStage>,
        metrics: Arc<LivewireMetrics>,
        attach: Arc<LivewireAttachments>,
    ) -> Self {
        Self {
            runtime,
            layout,
            stage,
            metrics,
            attach,
        }
    }

    pub fn owner_id() -> PluginId {
        PluginId::of::<crate::LivewirePlugin>()
    }

    pub fn on_ask_parts(self: Arc<Self>, inbound: MeshInbound) -> InboxFuture {
        Box::pin(async move { self.handle(inbound).await })
    }

    async fn handle(self: Arc<Self>, inbound: MeshInbound) -> Result<MeshReply, MeshHandlerError> {
        let header = LwHeader::decode(inbound.header()).map_err(|error| {
            MeshHandlerError::from(Bytes::from_static(error.message().as_bytes()))
        })?;
        let payload = inbound.payload().clone();
        let source: Option<OwnerId> = inbound.source();
        let op = header.op;
        let started = Instant::now();
        let outcome: Result<(LwReply, Bytes), InboundFailure> = match op {
            LwOp::Render => self.render(&header, &payload).await,
            // channel 非 0 的 Message 是接入节点代理的 WS 帧；channel 0 是
            // HTTP POST/QUERY 转发的 LwMessage 信封。
            LwOp::Message if header.channel != 0 => {
                self.attach.message(&header, source, &payload).await
            }
            LwOp::Connect => self.attach.connect(&header, source, &payload).await,
            LwOp::Detach => Ok(self.attach.detach_from_header(&header, source)),
            LwOp::Message => self.message(&header, &payload).await,
            LwOp::UploadAuth => self.upload_auth(&header, &payload).await,
            LwOp::UploadCommit => self.upload_commit(&header, &payload).await,
            LwOp::Notify | LwOp::NotificationAction => {
                crate::notify::session_reply(&self.runtime, op, &payload).await
            }
            LwOp::Relay => Err(InboundFailure::Wire),
            LwOp::Fetch { stream, index } => self.fetch(stream, index).await,
        };
        self.metrics
            .record_forward(owner_op(op), owner_outcome(&outcome));
        self.metrics
            .record_forward_micros(owner_op(op), started.elapsed().as_micros() as u64);
        // 失败也必须带 JSON body：接入节点把 owner 的 4xx 原样透传给浏览器，
        // 空 body 会让 runtime.js 拿到一个无法解析的错误响应。
        let (reply, body) = match outcome {
            Ok(pair) => pair,
            Err(error) => (LwReply::from(&error), error_body(&error)),
        };
        let metadata = reply
            .encode()
            .map_err(|_| MeshHandlerError::from(Bytes::from_static(b"livewire reply encode")))?;
        // 超帧回成 handler 文案而不是 TooLarge：接入进程据此记 Busy 并重试，
        // 与 owner 侧其余不可继续的失败同一处置。
        MeshReply::new(metadata, body)
            .map_err(|_| MeshHandlerError::from(Bytes::from_static(b"livewire reply too large")))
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
                // 本机没有这个 session 就没有任何理由在本机建页：session token 的
                // tag 是客户端可读可伪造的，回落到全新 mount 会让任意请求指定
                // 由哪个节点承担渲染。Missing 让接入节点在本地建页。
                Err(MountError::SessionUnauthorized | MountError::SessionUnavailable) => {
                    return Ok((LwReply::Missing, Bytes::new()))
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
            .document(mounted.chrome.title_or(&request.path), &mounted)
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
            // session 存在性守卫与 render 分支同源：session token 的 tag 客户端可读
            // 可伪造，owner 上查无此 session 就没有理由在 owner 建页，回 Missing 让
            // 接入节点本地重挂，否则伪造 cookie 就能指定由哪个节点承载。
            if let Some(session) = request.session.as_deref() {
                if !self.session_known(session) {
                    return Ok((LwReply::Missing, Bytes::new()));
                }
            }
            let remounted = self
                .runtime
                .remount(message, &viewer, request.session.as_deref())
                .await?;
            let session = remounted.session_changed.then_some(remounted.session);
            let body = self
                .runtime
                .encode_response(&remounted.response)
                .map_err(InboundFailure::Runtime)?;
            return inline_or_stream(200, session, Bytes::from(body), &self.stage)
                .map_err(InboundFailure::from);
        }
        let response = self.runtime.handle(message, &viewer).await?;
        let body = self
            .runtime
            .encode_response(&response)
            .map_err(InboundFailure::Runtime)?;
        inline_or_stream(200, None, Bytes::from(body), &self.stage).map_err(InboundFailure::from)
    }

    /// session 存在性探针：`touch_connection` 对空 page 只会在 session 表命中后
    /// 才报 PageNotFound，因此 SessionNotFound 唯一地证明该 session 不在本机。
    fn session_known(&self, session: &str) -> bool {
        !matches!(
            self.runtime.touch_connection(session, ""),
            Err(RuntimeError::SessionNotFound)
        )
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

fn owner_op(op: LwOp) -> ForwardOp {
    match op {
        LwOp::Render => ForwardOp::Render,
        LwOp::Message => ForwardOp::Message,
        LwOp::Connect => ForwardOp::Connect,
        LwOp::Detach => ForwardOp::Detach,
        LwOp::UploadAuth => ForwardOp::UploadAuth,
        LwOp::UploadCommit => ForwardOp::UploadCommit,
        LwOp::Notify => ForwardOp::Notify,
        LwOp::NotificationAction => ForwardOp::NotificationAction,
        LwOp::Relay => ForwardOp::Relay,
        LwOp::Fetch { .. } => ForwardOp::Fetch,
    }
}
