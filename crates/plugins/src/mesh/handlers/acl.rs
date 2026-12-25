use super::{MeshHandlerRegistrar, MeshHandlers};
use crate::mesh::plugin::MeshPlugin;
use crate::mesh::stream::MeshStream;
use crate::mesh::types::MeshCaller;
use kxed_core::AppErr;
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::collections::HashSet;
use std::future::Future;

pub(super) fn normalize_peers<I, S>(peers: I) -> HashSet<String>
where
    I: IntoIterator<Item = S>,
    S: Into<String>,
{
    peers
        .into_iter()
        .map(Into::into)
        .map(|slug| slug.trim().to_owned())
        .filter(|slug| !slug.is_empty())
        .collect()
}

impl MeshHandlers {
    /// 为指定方法或主题登记允许调用的 peer 白名单；重复设置时取交集（只收紧不放宽），空集合 fail-closed 拒绝全部对端。
    pub(crate) fn set_allowed_peers<I, S>(&self, method: impl Into<String>, peers: I)
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let method = method.into();
        let incoming = normalize_peers(peers);
        let mut inner = self.inner.write();
        match inner.acls.get_mut(&method) {
            Some(existing) => {
                existing.retain(|slug| incoming.contains(slug));
            }
            None => {
                inner.acls.insert(method, incoming);
            }
        }
    }

    /// 判定已验签对端 `peer_slug` 是否有权调用指定方法或主题（空 `peer_slug` 始终拒绝）。
    pub(crate) fn is_peer_allowed(&self, method: &str, peer_slug: &str) -> bool {
        let peer = peer_slug.trim();
        if peer.is_empty() {
            return false;
        }
        let inner = self.inner.read();
        match inner.acls.get(method) {
            Some(allowed) => allowed.contains(peer),
            None => true,
        }
    }
}

impl MeshHandlerRegistrar {
    #[allow(dead_code)]
    pub(crate) fn set_allowed_peers<I, S>(&self, method: impl Into<String>, peers: I)
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.handlers.set_allowed_peers(method, peers);
    }

    #[allow(dead_code)]
    pub(crate) fn register_call_with_peers<Req, Resp, F, Fut, I, S>(
        &self,
        method: impl Into<String>,
        allowed_peers: I,
        handler: F,
    ) -> bool
    where
        Req: DeserializeOwned + Send + 'static,
        Resp: Serialize + Send + 'static,
        F: Fn(MeshCaller, Req) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<Resp, AppErr>> + Send + 'static,
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let method = method.into();
        self.handlers
            .set_allowed_peers(method.clone(), allowed_peers);
        self.handlers.insert_call(method, handler)
    }

    #[allow(dead_code)]
    pub(crate) fn register_notify_with_peers<Evt, F, Fut, I, S>(
        &self,
        topic: impl Into<String>,
        allowed_peers: I,
        handler: F,
    ) -> bool
    where
        Evt: DeserializeOwned + Send + 'static,
        F: Fn(MeshCaller, Evt) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<(), AppErr>> + Send + 'static,
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let topic = topic.into();
        self.handlers
            .set_allowed_peers(topic.clone(), allowed_peers);
        self.handlers.insert_notify(topic, handler)
    }

    #[allow(dead_code)]
    pub(crate) fn register_stream_with_peers<Req, F, Fut, I, S>(
        &self,
        method: impl Into<String>,
        allowed_peers: I,
        handler: F,
    ) -> bool
    where
        Req: DeserializeOwned + Send + 'static,
        F: Fn(MeshCaller, Req, MeshStream) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<(), AppErr>> + Send + 'static,
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let method = method.into();
        self.handlers
            .set_allowed_peers(method.clone(), allowed_peers);
        self.handlers.insert_stream(method, handler)
    }
}

impl MeshPlugin {
    /// 为指定 RPC 方法、通知主题或双向流声明允许调用的已验签 `peer_slug` 白名单（fail-closed：空列表拒绝全部对端）。
    #[must_use]
    pub fn with_allowed_peers<I, S>(self, method: impl Into<String>, peers: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.handlers.set_allowed_peers(method, peers);
        self
    }

    /// 批量为多个方法或主题声明同一份已验签 `peer_slug` 白名单（fail-closed：空列表拒绝全部对端）。
    #[must_use]
    pub fn with_allowed_peers_for<M, MS, I, S>(self, methods: M, peers: I) -> Self
    where
        M: IntoIterator<Item = MS>,
        MS: Into<String>,
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let peer_list: Vec<String> = peers.into_iter().map(Into::into).collect();
        for method in methods {
            self.handlers
                .set_allowed_peers(method, peer_list.iter().cloned());
        }
        self
    }
}
