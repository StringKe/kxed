use super::{RuntimeViewPlugin, RuntimeViewState};
use crate::plugin::{
    Plugin, PluginDependencies, PluginDrain, PluginError, PluginFuture, PluginId, PluginResult,
    PluginShutdown, PluginStart,
};
use crate::{FabricState, ReceiverRejectMetrics};
use bytes::Bytes;
use kxed_fabric::{
    is_presence_control_kind, AskHandlerError, Envelope, EnvelopeParts, InboundMode,
    MailboxHandler, Reject, ReplyParts, KIND_TASK_EXECUTE,
};
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

mod barrier;
mod build;
mod parts;
mod resident_routes;
mod routes;
#[cfg(test)]
mod tests;

pub(crate) use build::build_mailbox_router;
use parts::{AskPartsHandler, TellPartsHandler};

type AskFuture = Pin<Box<dyn Future<Output = Result<Bytes, AskHandlerError>> + Send + 'static>>;
type Admission = Arc<
    dyn Fn(InboundMode, AdmissionPhase, &Envelope) -> Result<AdmissionStatus, Reject>
        + Send
        + Sync
        + 'static,
>;
type TellHandler = Arc<dyn Fn(Envelope) -> Result<(), Reject> + Send + Sync + 'static>;
type AskHandler = Arc<dyn Fn(Envelope) -> AskFuture + Send + Sync + 'static>;

const NO_ROUTE_REPLY: &[u8] = b"NoRoute";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum AdmissionStatus {
    Queued,
    Applied,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum AdmissionPhase {
    Validate,
    Commit,
}

struct Route<H> {
    owner: PluginId,
    admission: Option<Admission>,
    handler: H,
}

pub(crate) struct MailboxRouter {
    open: AtomicBool,
    task_eligible: bool,
    remote_task_rejects: Arc<ReceiverRejectMetrics>,
    tell: HashMap<u16, Route<TellHandler>>,
    ask: HashMap<u16, Route<AskHandler>>,
    tell_parts: HashMap<u16, Route<TellPartsHandler>>,
    ask_parts: HashMap<u16, Route<AskPartsHandler>>,
}

pub(crate) struct MailboxPlugin {
    after: Vec<PluginId>,
    router: Option<Arc<MailboxRouter>>,
}

impl MailboxPlugin {
    pub(crate) fn new(after: Vec<PluginId>) -> Self {
        Self {
            after,
            router: None,
        }
    }
}

impl Plugin for MailboxPlugin {
    fn cleanup_barrier(&self) -> crate::plugin::CleanupBarrier {
        crate::plugin::CleanupBarrier::Drain
    }

    fn dependencies(&self, dependencies: &mut PluginDependencies) {
        dependencies.require::<RuntimeViewPlugin>();
        for plugin in &self.after {
            dependencies.after_id(*plugin);
        }
    }

    fn start<'a>(&'a mut self, ctx: PluginStart) -> PluginFuture<'a> {
        Box::pin(async move {
            let kernel = ctx.state::<FabricState>()?;
            let view = ctx.state::<RuntimeViewState>()?;
            let router = build_mailbox_router(&view)?;
            kernel
                .handler
                .install(router.clone())
                .map_err(PluginError::message)?;
            self.router = Some(router);
            Ok(())
        })
    }

    fn drain<'a>(&'a mut self, ctx: PluginDrain) -> PluginFuture<'a> {
        Box::pin(async move {
            let tasks = barrier::run_task_barrier(&ctx).await;
            if let Some(router) = &self.router {
                router.open.store(false, Ordering::Release);
            }
            let fabric = ctx.state::<FabricState>()?.fabric.clone();
            let inbound = tokio::time::timeout(ctx.remaining(), fabric.wait_inbound_idle())
                .await
                .map_err(|_| PluginError::message("mailbox inbound drain timed out"));
            match (tasks, inbound) {
                (Ok(()), Ok(())) => Ok(()),
                (Err(error), Ok(())) | (Ok(()), Err(error)) => Err(error),
                (Err(tasks), Err(inbound)) => Err(format!("{tasks}; {inbound}").into()),
            }
        })
    }

    fn shutdown<'a>(&'a mut self, ctx: PluginShutdown) -> PluginFuture<'a> {
        Box::pin(async move {
            ctx.state::<FabricState>()?.handler.close();
            self.router.take();
            Ok(())
        })
    }
}

impl MailboxRouter {
    pub(crate) fn register_tell<F>(
        &mut self,
        kind: u16,
        owner: PluginId,
        handler: F,
    ) -> PluginResult
    where
        F: Fn(Envelope) -> Result<(), Reject> + Send + Sync + 'static,
    {
        self.insert_tell(kind, owner, None, handler)
    }

    #[allow(dead_code)]
    fn register_validated_tell<F, V>(
        &mut self,
        kind: u16,
        owner: PluginId,
        admission: V,
        handler: F,
    ) -> PluginResult
    where
        F: Fn(Envelope) -> Result<(), Reject> + Send + Sync + 'static,
        V: Fn(&Envelope) -> Result<(), Reject> + Send + Sync + 'static,
    {
        self.insert_tell(
            kind,
            owner,
            Some(Arc::new(move |_, _, envelope| {
                admission(envelope)?;
                Ok(AdmissionStatus::Queued)
            })),
            handler,
        )
    }

    pub(super) fn register_admitted_tell<F, V>(
        &mut self,
        kind: u16,
        owner: PluginId,
        admission: V,
        handler: F,
    ) -> PluginResult
    where
        F: Fn(Envelope) -> Result<(), Reject> + Send + Sync + 'static,
        V: Fn(InboundMode, AdmissionPhase, &Envelope) -> Result<AdmissionStatus, Reject>
            + Send
            + Sync
            + 'static,
    {
        self.insert_tell(kind, owner, Some(Arc::new(admission)), handler)
    }

    fn insert_tell<F>(
        &mut self,
        kind: u16,
        owner: PluginId,
        admission: Option<Admission>,
        handler: F,
    ) -> PluginResult
    where
        F: Fn(Envelope) -> Result<(), Reject> + Send + Sync + 'static,
    {
        if let Some(existing) = self.tell.get(&kind) {
            return Err(duplicate_route("tell", kind, existing.owner, owner));
        }
        self.tell.insert(
            kind,
            Route {
                owner,
                admission,
                handler: Arc::new(handler),
            },
        );
        Ok(())
    }

    pub(crate) fn register_ask<F>(&mut self, kind: u16, owner: PluginId, handler: F) -> PluginResult
    where
        F: Fn(Envelope) -> AskFuture + Send + Sync + 'static,
    {
        if let Some(existing) = self.ask.get(&kind) {
            return Err(duplicate_route("ask", kind, existing.owner, owner));
        }
        self.ask.insert(
            kind,
            Route {
                owner,
                admission: None,
                handler: Arc::new(handler),
            },
        );
        Ok(())
    }
}

impl MailboxHandler for MailboxRouter {
    fn admit(&self, mode: InboundMode, envelope: &Envelope) -> Result<(), Reject> {
        self.admission_status(mode, AdmissionPhase::Validate, envelope)
            .map(drop)
    }

    fn admit_envelope(&self, mode: InboundMode, envelope: &mut Envelope) -> Result<(), Reject> {
        envelope.route_applied = self.admission_status(mode, AdmissionPhase::Commit, envelope)?
            == AdmissionStatus::Applied;
        Ok(())
    }

    fn admit_parts(&self, mode: InboundMode, parts: &EnvelopeParts) -> Result<(), Reject> {
        self.parts_admit(mode, parts)
    }

    fn admit_envelope_parts(
        &self,
        mode: InboundMode,
        parts: &mut EnvelopeParts,
    ) -> Result<(), Reject> {
        self.parts_admit_envelope(mode, parts)
    }

    fn on_tell(&self, envelope: Envelope) {
        if let Err(reject) = self.route_tell(envelope) {
            tracing::warn!(?reject, "mailbox route rejected accepted Tell");
        }
    }

    fn route_tell(&self, envelope: Envelope) -> Result<(), Reject> {
        match self.tell.get(&envelope.kind) {
            Some(route) => (route.handler)(envelope),
            None => Err(Reject::NoRoute),
        }
    }

    fn route_tell_parts(&self, parts: EnvelopeParts) -> Result<(), Reject> {
        self.parts_route_tell(parts)
    }

    fn on_ask(&self, envelope: Envelope) -> AskFuture {
        match self.ask.get(&envelope.kind) {
            Some(route) => (route.handler)(envelope),
            None => {
                tracing::warn!(
                    target: "kxed::mailbox",
                    kind = envelope.kind,
                    "mailbox ask rejected: no route"
                );
                Box::pin(async { Err(AskHandlerError::from(Bytes::from_static(NO_ROUTE_REPLY))) })
            }
        }
    }

    fn on_ask_parts(
        &self,
        parts: EnvelopeParts,
    ) -> Pin<Box<dyn Future<Output = Result<ReplyParts, AskHandlerError>> + Send>> {
        self.parts_on_ask(parts)
    }
}

impl MailboxRouter {
    fn admission_status(
        &self,
        mode: InboundMode,
        phase: AdmissionPhase,
        envelope: &Envelope,
    ) -> Result<AdmissionStatus, Reject> {
        if !self.open.load(Ordering::Acquire) && !is_presence_control_kind(envelope.kind) {
            return Err(Reject::Busy);
        }
        let admission = if mode.is_ask() {
            self.ask
                .get(&envelope.kind)
                .map(|route| route.admission.as_ref())
        } else {
            self.tell
                .get(&envelope.kind)
                .map(|route| route.admission.as_ref())
        }
        .ok_or(Reject::NoRoute)?;
        if !self.task_eligible
            && (envelope.kind == KIND_TASK_EXECUTE || envelope.kind > kxed_fabric::KIND_RESERVED)
        {
            if mode.is_remote() {
                self.remote_task_rejects.record(Reject::Busy);
            }
            return Err(Reject::Busy);
        }
        match admission {
            Some(admission) => admission(mode, phase, envelope),
            None => Ok(AdmissionStatus::Queued),
        }
    }
}

impl Drop for MailboxPlugin {
    fn drop(&mut self) {
        if let Some(router) = &self.router {
            router.open.store(false, Ordering::Release);
        }
    }
}

fn duplicate_route(
    direction: &'static str,
    kind: u16,
    first: PluginId,
    second: PluginId,
) -> PluginError {
    PluginError::message(format!(
        "duplicate mailbox {direction} route {kind}: {} already owns it; {} cannot register it",
        first.name(),
        second.name()
    ))
}
