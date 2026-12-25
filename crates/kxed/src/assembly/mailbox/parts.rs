//! segmented（parts）mailbox 路由：`ask_parts` / `tell_parts` 路由表与 `MailboxHandler` 的四个 parts 方法。

use super::{
    AdmissionPhase, AdmissionStatus, MailboxRouter, NO_ROUTE_REPLY, Route, duplicate_route,
    mailbox_site,
};
use crate::plugin::{PluginId, PluginResult};
use bytes::Bytes;
use kxed_runtime::fabric::{
    AskHandlerError, Envelope, EnvelopeParts, InboundMode, KIND_TASK_EXECUTE, MailboxHandler,
    Reject, ReplyParts,
};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

pub(super) type AskPartsFuture =
    Pin<Box<dyn Future<Output = Result<ReplyParts, AskHandlerError>> + Send + 'static>>;
pub(super) type TellPartsHandler =
    Arc<dyn Fn(EnvelopeParts) -> Result<(), Reject> + Send + Sync + 'static>;
pub(super) type AskPartsHandler =
    Arc<dyn Fn(EnvelopeParts) -> AskPartsFuture + Send + Sync + 'static>;

impl MailboxRouter {
    /// 生产注册方只有 `livecell` feature 下的 mailbox build，关闭该 feature 时两个注册入口只剩测试使用。
    #[allow(dead_code)]
    pub(crate) fn register_tell_parts<F>(
        &mut self,
        kind: u16,
        owner: PluginId,
        handler: F,
    ) -> PluginResult
    where
        F: Fn(EnvelopeParts) -> Result<(), Reject> + Send + Sync + 'static,
    {
        if let Some(existing) = self.tell_parts.get(&kind) {
            return Err(duplicate_route("tell_parts", kind, existing.owner, owner));
        }
        self.tell_parts.insert(
            kind,
            Route {
                owner,
                admission: None,
                handler: Arc::new(handler),
            },
        );
        Ok(())
    }

    #[allow(dead_code)]
    pub(crate) fn register_ask_parts<F>(
        &mut self,
        kind: u16,
        owner: PluginId,
        handler: F,
    ) -> PluginResult
    where
        F: Fn(EnvelopeParts) -> AskPartsFuture + Send + Sync + 'static,
    {
        if let Some(existing) = self.ask_parts.get(&kind) {
            return Err(duplicate_route("ask_parts", kind, existing.owner, owner));
        }
        self.ask_parts.insert(
            kind,
            Route {
                owner,
                admission: None,
                handler: Arc::new(handler),
            },
        );
        Ok(())
    }

    /// metadata 为空时行为必须和非 parts 路径完全一致：既有 kind（presence、broadcast 等）从未注册进 parts 表，只有落到这个分支才能继续被路由。
    pub(super) fn parts_admit(
        &self,
        mode: InboundMode,
        parts: &EnvelopeParts,
    ) -> Result<(), Reject> {
        if parts.metadata().is_empty() {
            return self.admit(mode, parts.envelope());
        }
        self.parts_admission_status(mode, AdmissionPhase::Validate, parts.envelope())
            .map(drop)
    }

    pub(super) fn parts_admit_envelope(
        &self,
        mode: InboundMode,
        parts: &mut EnvelopeParts,
    ) -> Result<(), Reject> {
        let mut envelope = parts.envelope().clone();
        let metadata = parts.metadata().clone();
        if metadata.is_empty() {
            self.admit_envelope(mode, &mut envelope)?;
        } else {
            let status = self.parts_admission_status(mode, AdmissionPhase::Commit, &envelope)?;
            envelope.route_applied = status == AdmissionStatus::Applied;
        }
        // kind/dest/payload/metadata 都未变，只是把 admission 结果写回 route_applied；
        // `EnvelopeParts` 没有对外暴露 `&mut Envelope`，只能整体重建。
        *parts = EnvelopeParts::segmented(envelope, metadata)
            .expect("route_applied keeps the fields that already passed validation");
        Ok(())
    }

    pub(super) fn parts_route_tell(&self, parts: EnvelopeParts) -> Result<(), Reject> {
        if parts.metadata().is_empty() {
            return self.route_tell(parts.into_envelope());
        }
        match self.tell_parts.get(&parts.envelope().kind) {
            Some(route) => kxed_core::within_handler(|| (route.handler)(parts)),
            None => Err(Reject::NoRoute),
        }
    }

    pub(super) fn parts_on_ask(&self, parts: EnvelopeParts) -> AskPartsFuture {
        if parts.metadata().is_empty() {
            let future = self.on_ask(parts.into_envelope());
            return Box::pin(async move { future.await.and_then(ReplyParts::plain) });
        }
        match self.ask_parts.get(&parts.envelope().kind) {
            Some(route) => {
                let site = mailbox_site(parts.envelope().kind);
                let future = kxed_core::within_handler(|| (route.handler)(parts));
                Box::pin(kxed_core::within_handler_future(site, future))
            }
            None => {
                tracing::warn!(
                    target: "kxed::mailbox",
                    wire_kind = parts.envelope().kind,
                    "mailbox ask_parts rejected: no route"
                );
                Box::pin(async { Err(AskHandlerError::from(Bytes::from_static(NO_ROUTE_REPLY))) })
            }
        }
    }

    fn parts_admission_status(
        &self,
        mode: InboundMode,
        phase: AdmissionPhase,
        envelope: &Envelope,
    ) -> Result<AdmissionStatus, Reject> {
        if self.closed_to(envelope.kind) {
            return Err(Reject::Busy);
        }
        let kind = envelope.kind;
        let admission = if mode.is_ask() {
            self.ask_parts
                .get(&kind)
                .map(|route| route.admission.as_ref())
        } else {
            self.tell_parts
                .get(&kind)
                .map(|route| route.admission.as_ref())
        }
        .ok_or(Reject::NoRoute)?;
        if !self.task_eligible
            && (kind == KIND_TASK_EXECUTE || kind > kxed_runtime::fabric::KIND_RESERVED)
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
