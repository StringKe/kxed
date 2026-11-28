use crate::fabric::{
    AskHandlerError, Envelope, InboundMode, MailboxHandler, Reject, KIND_PRESENCE_EVICT,
    KIND_PRESENCE_PUT, KIND_PRESENCE_SYNC,
};
use crate::presence::members::{TopicMemberSource, TOPIC_MEMBERS_KIND};
use crate::presence::runtime::PresenceRuntime;
use bytes::Bytes;
use std::sync::Arc;

/// 拦截并处理 Presence 跨节点控制帧与主题成员查询的 `MailboxHandler` 装饰器，其余帧透传给内层处理器。
pub struct PresenceHandler {
    pub presence: Arc<PresenceRuntime>,
    inner: Arc<dyn MailboxHandler>,
    members: Option<Arc<dyn TopicMemberSource>>,
}

impl PresenceHandler {
    /// 包装内层 `MailboxHandler`，接入 Presence 路由增删与快照同步帧处理。
    pub fn wrap(presence: Arc<PresenceRuntime>, inner: Arc<dyn MailboxHandler>) -> Arc<Self> {
        Arc::new(Self {
            presence,
            inner,
            members: None,
        })
    }

    /// 同时回答对端的 topic 成员查询；没有 source 时这类 ask 按 `NoRoute` 拒绝。
    pub fn wrap_with_topic_members(
        presence: Arc<PresenceRuntime>,
        inner: Arc<dyn MailboxHandler>,
        members: Arc<dyn TopicMemberSource>,
    ) -> Arc<Self> {
        Arc::new(Self {
            presence,
            inner,
            members: Some(members),
        })
    }
}

impl MailboxHandler for PresenceHandler {
    fn admit(&self, mode: InboundMode, env: &Envelope) -> Result<(), Reject> {
        match env.kind {
            TOPIC_MEMBERS_KIND if mode.is_ask() => match self.members {
                Some(_) => Ok(()),
                None => Err(Reject::NoRoute),
            },
            KIND_PRESENCE_PUT => self.presence.validate_put(env),
            KIND_PRESENCE_EVICT => self.presence.validate_evict(env),
            KIND_PRESENCE_SYNC => self.presence.validate_sync(env),
            _ => self.inner.admit(mode, env),
        }
    }

    fn admit_envelope(&self, mode: InboundMode, env: &mut Envelope) -> Result<(), Reject> {
        if matches!(mode, InboundMode::RemoteTell) {
            let applied = match env.kind {
                KIND_PRESENCE_PUT => self.presence.apply_put(env),
                KIND_PRESENCE_EVICT => self.presence.apply_evict(env),
                KIND_PRESENCE_SYNC => self.presence.apply_sync(env),
                _ => return self.inner.admit_envelope(mode, env),
            };
            applied?;
            env.route_applied = true;
            return Ok(());
        }
        self.admit(mode, env)
    }

    fn on_tell(&self, env: Envelope) {
        if let Err(reject) = self.route_tell(env) {
            tracing::warn!(?reject, "Presence route rejected accepted Tell");
        }
    }

    fn route_tell(&self, env: Envelope) -> Result<(), Reject> {
        match env.kind {
            KIND_PRESENCE_PUT | KIND_PRESENCE_EVICT | KIND_PRESENCE_SYNC if env.route_applied => {
                Ok(())
            }
            KIND_PRESENCE_PUT => self.presence.apply_put(&env),
            KIND_PRESENCE_EVICT => self.presence.apply_evict(&env),
            KIND_PRESENCE_SYNC => self.presence.apply_sync(&env),
            _ => self.inner.route_tell(env),
        }
    }

    fn on_ask(
        &self,
        env: Envelope,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Bytes, AskHandlerError>> + Send>>
    {
        if env.kind != TOPIC_MEMBERS_KIND {
            return self.inner.on_ask(env);
        }
        let answer = match &self.members {
            Some(source) => self
                .presence
                .answer_topic_members(&env.payload, source.as_ref()),
            None => Err(AskHandlerError::Handler(Bytes::from_static(
                b"topic members are not served",
            ))),
        };
        Box::pin(async move { answer })
    }
}
