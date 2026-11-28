use super::echo::ProbeFrame;
use super::probe::PlacementProbes;
use crate::fabric::types::{
    AskHandlerError, Envelope, EnvelopeParts, InboundMode, MailboxHandler, Reject, ReplyParts,
    KIND_PLACEMENT_VIEW,
};
use bytes::Bytes;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

/// 把 `KIND_PLACEMENT_VIEW` 在进入应用 mailbox 之前截下来。放置探针是 Fabric 自己的控制面，facade 的 handler 既不认识它也不该为它注册路由。
pub(in crate::fabric::handle) struct PlacementProbeHandler {
    probes: Arc<PlacementProbes>,
    inner: Arc<dyn MailboxHandler>,
}

impl PlacementProbeHandler {
    pub(in crate::fabric::handle) fn new(
        probes: Arc<PlacementProbes>,
        inner: Arc<dyn MailboxHandler>,
    ) -> Self {
        Self { probes, inner }
    }

    /// 只认 reader 写进 envelope 的 session peer。让帧自己声明来源等于把 agreement 交给任意一个已握手对端伪造，正是这条探针要堵的洞。
    fn absorb(&self, env: &Envelope) {
        let (Some(node), Some(generation)) = (env.source, env.source_generation) else {
            return;
        };
        let Some(frame) = ProbeFrame::decode(&env.payload) else {
            return;
        };
        self.probes.record(node, generation, &frame);
    }
}

impl MailboxHandler for PlacementProbeHandler {
    fn admit(&self, mode: InboundMode, env: &Envelope) -> Result<(), Reject> {
        if env.kind == KIND_PLACEMENT_VIEW {
            return Ok(());
        }
        self.inner.admit(mode, env)
    }

    fn admit_envelope(&self, mode: InboundMode, env: &mut Envelope) -> Result<(), Reject> {
        if env.kind == KIND_PLACEMENT_VIEW {
            return Ok(());
        }
        self.inner.admit_envelope(mode, env)
    }

    fn admit_parts(&self, mode: InboundMode, parts: &EnvelopeParts) -> Result<(), Reject> {
        if parts.kind == KIND_PLACEMENT_VIEW {
            return Ok(());
        }
        self.inner.admit_parts(mode, parts)
    }

    fn admit_envelope_parts(
        &self,
        mode: InboundMode,
        parts: &mut EnvelopeParts,
    ) -> Result<(), Reject> {
        if parts.kind == KIND_PLACEMENT_VIEW {
            return Ok(());
        }
        self.inner.admit_envelope_parts(mode, parts)
    }

    fn on_tell(&self, env: Envelope) {
        if env.kind == KIND_PLACEMENT_VIEW {
            self.absorb(&env);
            return;
        }
        self.inner.on_tell(env);
    }

    fn route_tell(&self, env: Envelope) -> Result<(), Reject> {
        if env.kind == KIND_PLACEMENT_VIEW {
            self.absorb(&env);
            return Ok(());
        }
        self.inner.route_tell(env)
    }

    fn route_tell_parts(&self, parts: EnvelopeParts) -> Result<(), Reject> {
        if parts.kind == KIND_PLACEMENT_VIEW {
            self.absorb(parts.envelope());
            return Ok(());
        }
        self.inner.route_tell_parts(parts)
    }

    fn on_ask(
        &self,
        env: Envelope,
    ) -> Pin<Box<dyn Future<Output = Result<Bytes, AskHandlerError>> + Send>> {
        self.inner.on_ask(env)
    }

    fn on_ask_parts(
        &self,
        parts: EnvelopeParts,
    ) -> Pin<Box<dyn Future<Output = Result<ReplyParts, AskHandlerError>> + Send>> {
        self.inner.on_ask_parts(parts)
    }
}
