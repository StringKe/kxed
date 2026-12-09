use crate::mesh::error::RemoteError;
use crate::mesh::plugin::MeshPlugin;
use crate::mesh::protocol::{decode_payload, encode_payload};
use crate::mesh::stream::MeshStream;
use crate::mesh::types::MeshCaller;
use futures_util::future::BoxFuture;
use kxed_core::{AppCtx, AppErr};
use parking_lot::RwLock;
use serde::de::DeserializeOwned;
use serde::Serialize;
use std::collections::HashMap;
use std::future::Future;
use std::sync::Arc;

pub(crate) type CallHandlerFn = Arc<
    dyn Fn(MeshCaller, Vec<u8>) -> BoxFuture<'static, Result<Vec<u8>, RemoteError>> + Send + Sync,
>;

pub(crate) type NotifyHandlerFn =
    Arc<dyn Fn(MeshCaller, Vec<u8>) -> BoxFuture<'static, Result<(), RemoteError>> + Send + Sync>;

pub(crate) type StreamHandlerFn = Arc<
    dyn Fn(MeshCaller, Vec<u8>, MeshStream) -> BoxFuture<'static, Result<(), RemoteError>>
        + Send
        + Sync,
>;

#[derive(Default)]
struct MeshHandlersInner {
    calls: HashMap<String, CallHandlerFn>,
    notifies: HashMap<String, NotifyHandlerFn>,
    streams: HashMap<String, StreamHandlerFn>,
}

/// 节点本地注册的 RPC、异步通知与双向流处理器表。
#[derive(Clone, Default)]
pub(crate) struct MeshHandlers {
    inner: Arc<RwLock<MeshHandlersInner>>,
}

impl MeshHandlers {
    pub(crate) fn insert_call<Req, Resp, F, Fut>(&self, method: impl Into<String>, handler: F)
    where
        Req: DeserializeOwned + Send + 'static,
        Resp: Serialize + Send + 'static,
        F: Fn(MeshCaller, Req) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<Resp, AppErr>> + Send + 'static,
    {
        let handler = Arc::new(handler);
        let erased: CallHandlerFn = Arc::new(move |caller, payload| {
            let handler = Arc::clone(&handler);
            Box::pin(async move {
                let req: Req = decode_payload(&payload)
                    .map_err(|err| RemoteError::decode_failed(err.to_string()))?;
                let resp = handler(caller, req)
                    .await
                    .map_err(|err| RemoteError::from_app_err(&err))?;
                encode_payload(&resp).map_err(|err| RemoteError {
                    code: "mesh_encode_failed".to_owned(),
                    status: 500,
                    message: err.to_string(),
                    not_executed: false,
                })
            })
        });
        self.inner.write().calls.insert(method.into(), erased);
    }

    pub(crate) fn insert_notify<Evt, F, Fut>(&self, topic: impl Into<String>, handler: F)
    where
        Evt: DeserializeOwned + Send + 'static,
        F: Fn(MeshCaller, Evt) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<(), AppErr>> + Send + 'static,
    {
        let handler = Arc::new(handler);
        let erased: NotifyHandlerFn = Arc::new(move |caller, payload| {
            let handler = Arc::clone(&handler);
            Box::pin(async move {
                let evt: Evt = decode_payload(&payload)
                    .map_err(|err| RemoteError::decode_failed(err.to_string()))?;
                handler(caller, evt)
                    .await
                    .map_err(|err| RemoteError::from_app_err(&err))
            })
        });
        self.inner.write().notifies.insert(topic.into(), erased);
    }

    pub(crate) fn insert_stream<Req, F, Fut>(&self, method: impl Into<String>, handler: F)
    where
        Req: DeserializeOwned + Send + 'static,
        F: Fn(MeshCaller, Req, MeshStream) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<(), AppErr>> + Send + 'static,
    {
        let handler = Arc::new(handler);
        let erased: StreamHandlerFn = Arc::new(move |caller, payload, stream| {
            let handler = Arc::clone(&handler);
            Box::pin(async move {
                let req: Req = decode_payload(&payload)
                    .map_err(|err| RemoteError::decode_failed(err.to_string()))?;
                handler(caller, req, stream)
                    .await
                    .map_err(|err| RemoteError::from_app_err(&err))
            })
        });
        self.inner.write().streams.insert(method.into(), erased);
    }

    pub(crate) fn get_call(&self, method: &str) -> Option<CallHandlerFn> {
        self.inner.read().calls.get(method).cloned()
    }

    pub(crate) fn get_notify(&self, topic: &str) -> Option<NotifyHandlerFn> {
        self.inner.read().notifies.get(topic).cloned()
    }

    pub(crate) fn get_stream(&self, method: &str) -> Option<StreamHandlerFn> {
        self.inner.read().streams.get(method).cloned()
    }
}

/// 供同 crate 协作插件（如 `DomainEventsPlugin`）动态注册内部 Mesh topic 与 RPC 的句柄。
#[derive(Clone)]
pub(crate) struct MeshHandlerRegistrar {
    handlers: MeshHandlers,
}

impl MeshHandlerRegistrar {
    pub(crate) fn new(handlers: MeshHandlers) -> Self {
        Self { handlers }
    }

    #[allow(dead_code)]
    pub(crate) fn register_call<Req, Resp, F, Fut>(&self, method: impl Into<String>, handler: F)
    where
        Req: DeserializeOwned + Send + 'static,
        Resp: Serialize + Send + 'static,
        F: Fn(MeshCaller, Req) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<Resp, AppErr>> + Send + 'static,
    {
        self.handlers.insert_call(method, handler);
    }

    #[allow(dead_code)]
    pub(crate) fn register_notify<Evt, F, Fut>(&self, topic: impl Into<String>, handler: F)
    where
        Evt: DeserializeOwned + Send + 'static,
        F: Fn(MeshCaller, Evt) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<(), AppErr>> + Send + 'static,
    {
        self.handlers.insert_notify(topic, handler);
    }
}

impl MeshPlugin {
    /// 注册带 [`AppCtx`] 注入的同步 RPC 处理器，签名与 HTTP/Procedure 保持一致。
    #[must_use]
    pub fn with_call_handler_ctx<Req, Resp, F, Fut>(
        self,
        method: impl Into<String>,
        handler: F,
    ) -> Self
    where
        Req: DeserializeOwned + Send + 'static,
        Resp: Serialize + Send + 'static,
        F: Fn(AppCtx, MeshCaller, Req) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<Resp, AppErr>> + Send + 'static,
    {
        self.handlers
            .insert_call(method, move |caller: MeshCaller, req: Req| {
                let ctx = caller.ctx().clone();
                handler(ctx, caller, req)
            });
        self
    }

    /// 注册带 [`AppCtx`] 注入的异步通知处理器。
    #[must_use]
    pub fn with_notify_handler_ctx<Evt, F, Fut>(self, topic: impl Into<String>, handler: F) -> Self
    where
        Evt: DeserializeOwned + Send + 'static,
        F: Fn(AppCtx, MeshCaller, Evt) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<(), AppErr>> + Send + 'static,
    {
        self.handlers
            .insert_notify(topic, move |caller: MeshCaller, evt: Evt| {
                let ctx = caller.ctx().clone();
                handler(ctx, caller, evt)
            });
        self
    }

    /// 注册带 [`AppCtx`] 注入的双向实时流处理器。
    #[must_use]
    pub fn with_stream_handler_ctx<Req, F, Fut>(self, method: impl Into<String>, handler: F) -> Self
    where
        Req: DeserializeOwned + Send + 'static,
        F: Fn(AppCtx, MeshCaller, Req, MeshStream) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<(), AppErr>> + Send + 'static,
    {
        self.handlers.insert_stream(
            method,
            move |caller: MeshCaller, req: Req, stream: MeshStream| {
                let ctx = caller.ctx().clone();
                handler(ctx, caller, req, stream)
            },
        );
        self
    }
}

#[cfg(test)]
#[allow(dead_code)]
pub(crate) fn test_mesh_loopback_pair(
    slug_a: &str,
    slug_b: &str,
) -> (
    (crate::mesh::MeshClient, MeshHandlerRegistrar),
    (crate::mesh::MeshClient, MeshHandlerRegistrar),
) {
    use crate::mesh::client::{MeshClient, MeshRuntime};
    use crate::mesh::protocol::MeshFrame;
    use crate::mesh::registry::MeshRegistry;
    use crate::mesh::session::{PeerSession, SessionShared};
    use crate::mesh::types::MeshDirection;
    use parking_lot::Mutex;
    use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize};
    use std::time::Duration;
    use tokio::sync::{mpsc, Notify};
    use tokio_util::sync::CancellationToken;

    let reg_a = Arc::new(MeshRegistry::new());
    let reg_b = Arc::new(MeshRegistry::new());
    let handlers_a = MeshHandlers::default();
    let handlers_b = MeshHandlers::default();
    let ctx_a = AppCtx::new(kxed_core::plugin::AppState::default());
    let ctx_b = AppCtx::new(kxed_core::plugin::AppState::default());

    let wire = |reg: &Arc<MeshRegistry>,
                local: &str,
                remote: &str,
                remote_handlers: MeshHandlers,
                remote_ctx: AppCtx| {
        let (frame_tx, mut frame_rx) = mpsc::channel::<MeshFrame>(64);
        let shared = Arc::new(SessionShared {
            session_id: 1,
            peer_slug: remote.to_owned(),
            instance_id: format!("{remote}-1"),
            direction: MeshDirection::Outbound,
            max_frame_bytes: 64 * 1024,
            max_in_flight: 64,
            stream_initial_credits: 16,
            next_stream_id: AtomicU64::new(1),
            peer_draining: AtomicBool::new(false),
            in_flight: AtomicUsize::new(0),
            ewma_rtt_us: AtomicU64::new(0),
            pending_ping: Mutex::new(None),
            frame_tx,
            pending_calls: Mutex::new(HashMap::new()),
            pending_acks: Mutex::new(HashMap::new()),
            streams: Mutex::new(HashMap::new()),
            inbound_tasks: Mutex::new(HashMap::new()),
            closed: CancellationToken::new(),
            global_in_flight: Arc::new(AtomicUsize::new(0)),
            drain_notify: Arc::new(Notify::new()),
        });
        reg.register(PeerSession {
            shared: Arc::clone(&shared),
        });
        let caller_slug = local.to_owned();
        tokio::spawn(async move {
            while let Some(frame) = frame_rx.recv().await {
                match frame {
                    MeshFrame::Notify {
                        id,
                        topic,
                        payload,
                        ack,
                        meta,
                    } => {
                        let caller = MeshCaller::new(
                            caller_slug.clone(),
                            format!("{caller_slug}-1"),
                            meta,
                            remote_ctx.clone(),
                        );
                        let err = match remote_handlers.get_notify(&topic) {
                            Some(h) => h(caller, payload).await.err(),
                            None => Some(RemoteError::not_found(&topic)),
                        };
                        if ack {
                            if let Some(tx) = shared.pending_acks.lock().remove(&id) {
                                let _ = tx.send(err);
                            }
                        }
                    }
                    MeshFrame::Call {
                        id,
                        method,
                        payload,
                        meta,
                        ..
                    } => {
                        let caller = MeshCaller::new(
                            caller_slug.clone(),
                            format!("{caller_slug}-1"),
                            meta,
                            remote_ctx.clone(),
                        );
                        let res = match remote_handlers.get_call(&method) {
                            Some(h) => h(caller, payload).await,
                            None => Err(RemoteError::not_found(&method)),
                        };
                        if let Some(tx) = shared.pending_calls.lock().remove(&id) {
                            let _ = tx.send(res);
                        }
                    }
                    _ => {}
                }
            }
        });
    };

    wire(&reg_a, slug_a, slug_b, handlers_b.clone(), ctx_b.clone());
    wire(&reg_b, slug_b, slug_a, handlers_a.clone(), ctx_a.clone());

    let client_a = MeshClient::new(
        Some(Arc::new(MeshRuntime {
            local_slug: slug_a.to_owned(),
            local_instance_id: format!("{slug_a}-1"),
            default_call_timeout: Duration::from_secs(5),
            registry: reg_a,
        })),
        &ctx_a,
    );
    let client_b = MeshClient::new(
        Some(Arc::new(MeshRuntime {
            local_slug: slug_b.to_owned(),
            local_instance_id: format!("{slug_b}-1"),
            default_call_timeout: Duration::from_secs(5),
            registry: reg_b,
        })),
        &ctx_b,
    );
    (
        (client_a, MeshHandlerRegistrar::new(handlers_a)),
        (client_b, MeshHandlerRegistrar::new(handlers_b)),
    )
}
