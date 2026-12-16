mod acl;
#[cfg(test)]
mod loopback;

#[cfg(test)]
#[allow(unused_imports)]
pub(crate) use loopback::test_mesh_loopback_pair;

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
use std::collections::{HashMap, HashSet};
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
    acls: HashMap<String, HashSet<String>>,
}

/// 节点本地注册的 RPC、异步通知与双向流处理器表。
#[derive(Clone, Default)]
pub(crate) struct MeshHandlers {
    inner: Arc<RwLock<MeshHandlersInner>>,
}

impl MeshHandlers {
    pub(crate) fn insert_call<Req, Resp, F, Fut>(
        &self,
        method: impl Into<String>,
        handler: F,
    ) -> bool
    where
        Req: DeserializeOwned + Send + 'static,
        Resp: Serialize + Send + 'static,
        F: Fn(MeshCaller, Req) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<Resp, AppErr>> + Send + 'static,
    {
        let method = method.into();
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
        let mut inner = self.inner.write();
        if inner.calls.contains_key(&method) {
            tracing::warn!(
                target: "kxed::mesh",
                method = %method,
                "duplicate mesh call handler registration rejected; keeping existing handler"
            );
            return false;
        }
        inner.calls.insert(method, erased);
        true
    }

    pub(crate) fn insert_notify<Evt, F, Fut>(&self, topic: impl Into<String>, handler: F) -> bool
    where
        Evt: DeserializeOwned + Send + 'static,
        F: Fn(MeshCaller, Evt) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<(), AppErr>> + Send + 'static,
    {
        let topic = topic.into();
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
        let mut inner = self.inner.write();
        if inner.notifies.contains_key(&topic) {
            tracing::warn!(
                target: "kxed::mesh",
                topic = %topic,
                "duplicate mesh notify handler registration rejected; keeping existing handler"
            );
            return false;
        }
        inner.notifies.insert(topic, erased);
        true
    }

    pub(crate) fn insert_stream<Req, F, Fut>(&self, method: impl Into<String>, handler: F) -> bool
    where
        Req: DeserializeOwned + Send + 'static,
        F: Fn(MeshCaller, Req, MeshStream) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<(), AppErr>> + Send + 'static,
    {
        let method = method.into();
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
        let mut inner = self.inner.write();
        if inner.streams.contains_key(&method) {
            tracing::warn!(
                target: "kxed::mesh",
                method = %method,
                "duplicate mesh stream handler registration rejected; keeping existing handler"
            );
            return false;
        }
        inner.streams.insert(method, erased);
        true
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

/// 供同 crate 协作插件（如 `DomainEventsPlugin`、`AuthPlugin`）动态注册内部 Mesh topic 与 RPC 的句柄。
#[derive(Clone)]
pub(crate) struct MeshHandlerRegistrar {
    handlers: MeshHandlers,
}

impl MeshHandlerRegistrar {
    pub(crate) fn new(handlers: MeshHandlers) -> Self {
        Self { handlers }
    }

    #[allow(dead_code)]
    pub(crate) fn register_call<Req, Resp, F, Fut>(
        &self,
        method: impl Into<String>,
        handler: F,
    ) -> bool
    where
        Req: DeserializeOwned + Send + 'static,
        Resp: Serialize + Send + 'static,
        F: Fn(MeshCaller, Req) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<Resp, AppErr>> + Send + 'static,
    {
        self.handlers.insert_call(method, handler)
    }

    #[allow(dead_code)]
    pub(crate) fn register_notify<Evt, F, Fut>(&self, topic: impl Into<String>, handler: F) -> bool
    where
        Evt: DeserializeOwned + Send + 'static,
        F: Fn(MeshCaller, Evt) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<(), AppErr>> + Send + 'static,
    {
        self.handlers.insert_notify(topic, handler)
    }

    #[allow(dead_code)]
    pub(crate) fn register_stream<Req, F, Fut>(&self, method: impl Into<String>, handler: F) -> bool
    where
        Req: DeserializeOwned + Send + 'static,
        F: Fn(MeshCaller, Req, MeshStream) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<(), AppErr>> + Send + 'static,
    {
        self.handlers.insert_stream(method, handler)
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
