use crate::mesh::error::RemoteError;
use crate::mesh::protocol::{decode_payload, encode_payload};
use crate::mesh::stream::MeshStream;
use crate::mesh::types::MeshCaller;
use futures_util::future::BoxFuture;
use kxed_core::AppErr;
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
