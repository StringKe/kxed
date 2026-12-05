use crate::mesh::error::RemoteError;
use crate::mesh::plugin::MeshPlugin;
use crate::mesh::protocol::{decode_payload, encode_payload};
use crate::mesh::stream::MeshStream;
use crate::mesh::types::MeshCaller;
use futures_util::future::BoxFuture;
use kxed_core::{AppCtx, AppErr};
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

/// 节点本地注册的 RPC、异步通知与双向流处理器表。
#[derive(Clone, Default)]
pub(crate) struct MeshHandlers {
    calls: HashMap<String, CallHandlerFn>,
    notifies: HashMap<String, NotifyHandlerFn>,
    streams: HashMap<String, StreamHandlerFn>,
}

impl MeshHandlers {
    pub(crate) fn insert_call<Req, Resp, F, Fut>(&mut self, method: impl Into<String>, handler: F)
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
        self.calls.insert(method.into(), erased);
    }

    pub(crate) fn insert_notify<Evt, F, Fut>(&mut self, topic: impl Into<String>, handler: F)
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
        self.notifies.insert(topic.into(), erased);
    }

    pub(crate) fn insert_stream<Req, F, Fut>(&mut self, method: impl Into<String>, handler: F)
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
        self.streams.insert(method.into(), erased);
    }

    pub(crate) fn get_call(&self, method: &str) -> Option<CallHandlerFn> {
        self.calls.get(method).cloned()
    }

    pub(crate) fn get_notify(&self, topic: &str) -> Option<NotifyHandlerFn> {
        self.notifies.get(topic).cloned()
    }

    pub(crate) fn get_stream(&self, method: &str) -> Option<StreamHandlerFn> {
        self.streams.get(method).cloned()
    }
}

impl MeshPlugin {
    /// 注册带 [`AppCtx`] 注入的同步 RPC 处理器，签名与 HTTP/Procedure 保持一致。
    #[must_use]
    pub fn with_call_handler_ctx<Req, Resp, F, Fut>(
        mut self,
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
    pub fn with_notify_handler_ctx<Evt, F, Fut>(
        mut self,
        topic: impl Into<String>,
        handler: F,
    ) -> Self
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
    pub fn with_stream_handler_ctx<Req, F, Fut>(
        mut self,
        method: impl Into<String>,
        handler: F,
    ) -> Self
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
