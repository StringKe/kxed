//! owner 侧入站处理：把会话 kind 的分段 ask 翻译成 engine 调用并回 LcReply。

use super::attach::LivecellAttachments;
use super::failure::{error_body, owner_outcome, InboundFailure};
use super::stream::stage::{inline_or_stream, StreamStage};
use super::wire::{
    LcHeader, LcMessage, LcOp, LcRender, LcReply, LcUploadAuth, LcUploadCommit,
    LcUploadCredentials, LcUploadRelease,
};
use crate::mesh::{MeshHandlerError, MeshInbound, MeshReply, OwnerId};
use crate::metrics::{ForwardOp, LivecellMetrics, RemountOutcome};
use bytes::Bytes;
use kxed_core::plugin::PluginId;
use kxed_livecell::{
    ClientKind, Layout, LivecellRuntime, MountError, MountedPage, RuntimeError, UploadCredentials,
};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Instant;

pub type InboxFuture = Pin<Box<dyn Future<Output = Result<MeshReply, MeshHandlerError>> + Send>>;

/// build 期由 host 的 mesh 装配从 plugin state 读出：会话 kind 的 ask 路由
/// 只在 forward 开启时注册，N=1 不进这张表。
pub struct LivecellInbound {
    runtime: Arc<LivecellRuntime>,
    layout: Layout,
    stage: Arc<StreamStage>,
    metrics: Arc<LivecellMetrics>,
    attach: Arc<LivecellAttachments>,
}

impl LivecellInbound {
    pub(crate) fn new(
        runtime: Arc<LivecellRuntime>,
        layout: Layout,
        stage: Arc<StreamStage>,
        metrics: Arc<LivecellMetrics>,
        attach: Arc<LivecellAttachments>,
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
        PluginId::of::<crate::LivecellPlugin>()
    }

    pub fn on_ask_parts(self: Arc<Self>, inbound: MeshInbound) -> InboxFuture {
        Box::pin(async move { self.handle(inbound).await })
    }

    async fn handle(self: Arc<Self>, inbound: MeshInbound) -> Result<MeshReply, MeshHandlerError> {
        let header = LcHeader::decode(inbound.header()).map_err(|error| {
            MeshHandlerError::from(Bytes::from_static(error.message().as_bytes()))
        })?;
        let payload = inbound.payload().clone();
        let source: Option<OwnerId> = inbound.source();
        let op = header.op;
        let started = Instant::now();
        let viewer = header.viewer();
        let outcome: Result<(LcReply, Bytes), InboundFailure> = crate::as_viewer(&viewer, async {
            match op {
                LcOp::Render => self.render(&header, &payload).await,
                // channel 非 0 的 Message 是接入节点代理的 WS 帧；channel 0 是
                // HTTP POST/QUERY 转发的 LcMessage 信封。
                LcOp::Message if header.channel != 0 => {
                    self.attach.message(&header, source, &payload).await
                }
                LcOp::Connect => self.attach.connect(&header, source, &payload).await,
                LcOp::Detach => Ok(self.attach.detach_from_header(&header, source)),
                LcOp::Message => self.message(&header, &payload).await,
                LcOp::UploadAuth => self.upload_auth(&header, &payload).await,
                LcOp::UploadCommit => self.upload_commit(&header, &payload).await,
                LcOp::UploadRelease => self.upload_release(&payload),
                LcOp::Notify | LcOp::NotificationAction => {
                    crate::notify::session_reply(&self.runtime, op, &payload).await
                }
                LcOp::Relay => Err(InboundFailure::Wire),
                LcOp::Fetch { stream, index } => self.fetch(stream, index).await,
            }
        })
        .await;
        self.metrics.record_owner(
            owner_op(op),
            owner_outcome(&outcome),
            started.elapsed().as_micros() as u64,
        );
        // 失败也必须带 JSON body：接入节点把 owner 的 4xx 原样透传给浏览器，
        // 空 body 会让 runtime.js 拿到一个无法解析的错误响应。
        let (reply, body) = match outcome {
            Ok(pair) => pair,
            Err(error) => (LcReply::from(&error), error_body(&error)),
        };
        let metadata = reply
            .encode()
            .map_err(|_| MeshHandlerError::from(Bytes::from_static(b"livecell reply encode")))?;
        // 超帧回成 handler 文案而不是 TooLarge：接入进程据此记 Busy 并重试，
        // 与 owner 侧其余不可继续的失败同一处置。
        MeshReply::new(metadata, body)
            .map_err(|_| MeshHandlerError::from(Bytes::from_static(b"livecell reply too large")))
    }

    async fn fetch(&self, stream: u64, index: u32) -> Result<(LcReply, Bytes), InboundFailure> {
        match self.stage.fetch(stream, index) {
            Some(chunk) => Ok((
                LcReply::Inline {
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
        header: &LcHeader,
        payload: &[u8],
    ) -> Result<(LcReply, Bytes), InboundFailure> {
        let request: LcRender =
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
                    return Ok((LcReply::Missing, Bytes::new()))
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
        let rendered = self.document(&request.path, &mounted, session_changed);
        // 接入节点拿不到 page token，失败分支不回收就只能等过期，期间占着 max_pages。
        if rendered.is_err() {
            let _ = self.runtime.drop_page(&mounted.page).await;
        }
        rendered
    }

    fn document(
        &self,
        path: &str,
        mounted: &MountedPage,
        session_changed: Option<String>,
    ) -> Result<(LcReply, Bytes), InboundFailure> {
        let document = self
            .layout
            .document(mounted.chrome.title_or(path), mounted)
            .to_html()
            .map_err(InboundFailure::Document)?;
        self.runtime.check_document_html(&document)?;
        inline_or_stream(200, session_changed, Bytes::from(document), &self.stage)
            .map_err(InboundFailure::from)
    }

    async fn message(
        &self,
        header: &LcHeader,
        payload: &[u8],
    ) -> Result<(LcReply, Bytes), InboundFailure> {
        let request: LcMessage =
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
                    return Ok((LcReply::Missing, Bytes::new()));
                }
            }
            let commands = self.attach.commands();
            let session = request.session.as_deref();
            let remounted =
                crate::remount_detached(&self.runtime, commands, message, &viewer, session)
                    .await
                    .inspect_err(|error| {
                        self.metrics.record_remount(RemountOutcome::of_error(error))
                    })?;
            return self.remount_reply(remounted).await;
        }
        let query = message.kind == ClientKind::Query;
        let commands = self.attach.commands();
        let response = crate::handle_detached(&self.runtime, commands, message, &viewer).await?;
        let body = self.runtime.encode_response(&response)?;
        // 写命令已执行并记入去重：Busy 会被当成执行前被拒而重发到同样满的暂存表，
        // Undelivered 让浏览器重挂取回已生效的状态。
        inline_or_stream(200, None, Bytes::from(body), &self.stage).map_err(|error| match query {
            true => InboundFailure::from(error),
            false => InboundFailure::Undelivered,
        })
    }

    /// 回复送不出去时新 page 的 token 到不了浏览器：立即回收，接入节点据 Busy 本地重挂，
    /// 否则 owner 上留下占着 max_pages 的孤儿 page。
    async fn remount_reply(
        &self,
        remounted: kxed_livecell::Remounted,
    ) -> Result<(LcReply, Bytes), InboundFailure> {
        let page = remounted.response.page.clone();
        let session = remounted.session_changed.then_some(remounted.session);
        let reply = self
            .runtime
            .encode_response(&remounted.response)
            .map_err(InboundFailure::Runtime)
            .and_then(|body| {
                inline_or_stream(200, session, Bytes::from(body), &self.stage)
                    .map_err(InboundFailure::from)
            });
        self.metrics.record_remount(match &reply {
            Ok(_) => RemountOutcome::Ok,
            Err(InboundFailure::Wire) => RemountOutcome::Capacity,
            Err(_) => RemountOutcome::Invalid,
        });
        if reply.is_err() {
            let _ = self.runtime.drop_page(&page).await;
        }
        reply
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
        header: &LcHeader,
        payload: &[u8],
    ) -> Result<(LcReply, Bytes), InboundFailure> {
        let request: LcUploadAuth =
            serde_json::from_slice(payload).map_err(|_| InboundFailure::Payload)?;
        let viewer = header.viewer();
        let credentials = UploadCredentials::from(request.credentials);
        let ticket = self
            .runtime
            .upload_authorize_with_nonce(&credentials, &viewer, request.size, request.nonce)
            .await?;
        let body = serde_json::to_vec(&serde_json::json!({ "ticket": ticket }))
            .map_err(|_| InboundFailure::Payload)?;
        Ok((
            LcReply::Inline {
                http_status: 200,
                session: None,
            },
            Bytes::from(body),
        ))
    }

    async fn upload_commit(
        &self,
        header: &LcHeader,
        payload: &[u8],
    ) -> Result<(LcReply, Bytes), InboundFailure> {
        let request: LcUploadCommit =
            serde_json::from_slice(payload).map_err(|_| InboundFailure::Payload)?;
        let viewer = header.viewer();
        self.runtime
            .upload_commit(request.ticket, &request.uploaded, &viewer)
            .await?;
        Ok((
            LcReply::Inline {
                http_status: 200,
                session: None,
            },
            Bytes::new(),
        ))
    }

    fn upload_release(&self, payload: &[u8]) -> Result<(LcReply, Bytes), InboundFailure> {
        let request: LcUploadRelease =
            serde_json::from_slice(payload).map_err(|_| InboundFailure::Payload)?;
        self.runtime.upload_release_nonce(&request.nonce);
        Ok((
            LcReply::Inline {
                http_status: 200,
                session: None,
            },
            Bytes::new(),
        ))
    }
}

impl From<LcUploadCredentials> for UploadCredentials {
    fn from(value: LcUploadCredentials) -> Self {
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

fn owner_op(op: LcOp) -> ForwardOp {
    match op {
        LcOp::Render => ForwardOp::Render,
        LcOp::Message => ForwardOp::Message,
        LcOp::Connect => ForwardOp::Connect,
        LcOp::Detach => ForwardOp::Detach,
        LcOp::UploadAuth => ForwardOp::UploadAuth,
        LcOp::UploadCommit => ForwardOp::UploadCommit,
        LcOp::UploadRelease => ForwardOp::UploadRelease,
        LcOp::Notify => ForwardOp::Notify,
        LcOp::NotificationAction => ForwardOp::NotificationAction,
        LcOp::Relay => ForwardOp::Relay,
        LcOp::Fetch { .. } => ForwardOp::Fetch,
    }
}
