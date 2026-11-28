use super::super::{EventPlugin, PresencePlugin, RuntimeViewPlugin, RuntimeViewState};
use super::{AdmissionPhase, AdmissionStatus, MailboxRouter};
use crate::mailbox::{AppMailbox, DispatchRegistration};
use crate::plugin::{PluginId, PluginResult};
use bytes::Bytes;
use kxed_runtime::fabric::{
    AskHandlerError, InboundMode, MailboxHandler, KIND_BROADCAST, KIND_BROADCAST_EVENT,
    KIND_CONNECTION_EVENT, KIND_CONNECTION_PUSH, KIND_EVENT, KIND_PRESENCE_EVICT,
    KIND_PRESENCE_PUT, KIND_PRESENCE_SYNC, KIND_TASK_CANCEL, KIND_TASK_CRON_ADMIT,
    KIND_TASK_CRON_CANCEL, KIND_TASK_CRON_SEEN_HANDOFF, KIND_TASK_EXECUTE, KIND_TASK_PROGRESS,
    KIND_TASK_RESULT, KIND_TASK_SETTLE, KIND_TASK_STATUS,
};
use kxed_runtime::task::{TaskControlOperation, TaskService};
use std::sync::Arc;

pub(super) fn build_app_mailbox(view: &RuntimeViewState) -> Arc<AppMailbox> {
    let runtime = &view.runtime;
    Arc::new(AppMailbox {
        presence: runtime.presence.clone(),
        topics: runtime.topics.clone(),
        events: runtime.events.clone(),
        fabric: runtime.fabric.clone(),
        capabilities: runtime.capabilities,
        dispatch_load: runtime.dispatch_load.clone(),
        connection_push_rejects: runtime.connection_push_rejects.clone(),
        runtime: Arc::downgrade(runtime),
    })
}

pub(super) fn register_presence_routes(
    router: &mut MailboxRouter,
    mailbox: &Arc<AppMailbox>,
) -> PluginResult {
    let owner = PluginId::of::<PresencePlugin>();
    for kind in [KIND_PRESENCE_PUT, KIND_PRESENCE_EVICT, KIND_PRESENCE_SYNC] {
        let presence = mailbox.presence.clone();
        let handler = mailbox.clone();
        router.register_admitted_tell(
            kind,
            owner,
            move |mode, phase, envelope| {
                if matches!(mode, InboundMode::RemoteTell) && phase == AdmissionPhase::Commit {
                    match kind {
                        KIND_PRESENCE_PUT => presence.apply_put(envelope),
                        KIND_PRESENCE_EVICT => presence.apply_evict(envelope),
                        KIND_PRESENCE_SYNC => presence.apply_sync(envelope),
                        _ => unreachable!("fixed Presence route kind"),
                    }?;
                    return Ok(AdmissionStatus::Applied);
                }
                match kind {
                    KIND_PRESENCE_PUT => presence.validate_put(envelope),
                    KIND_PRESENCE_EVICT => presence.validate_evict(envelope),
                    KIND_PRESENCE_SYNC => presence.validate_sync(envelope),
                    _ => unreachable!("fixed Presence route kind"),
                }?;
                Ok(AdmissionStatus::Queued)
            },
            move |envelope| handler.route_tell(envelope),
        )?;
    }
    let members = mailbox.runtime.clone();
    router.register_ask(
        kxed_runtime::presence::TOPIC_MEMBERS_KIND,
        owner,
        move |envelope| {
            let runtime = members.upgrade();
            Box::pin(async move {
                let runtime = runtime.ok_or(AskHandlerError::Handler(Bytes::from_static(
                    b"runtime closed",
                )))?;
                runtime
                    .presence
                    .answer_topic_members(&envelope.payload, &*runtime)
            })
        },
    )?;
    for kind in [KIND_BROADCAST, KIND_BROADCAST_EVENT] {
        register_tell(router, kind, owner, mailbox)?;
    }
    for kind in [KIND_CONNECTION_PUSH, KIND_CONNECTION_EVENT] {
        register_connection_tell(router, kind, owner, mailbox)?;
    }
    Ok(())
}

pub(super) fn register_event_routes(
    router: &mut MailboxRouter,
    mailbox: &Arc<AppMailbox>,
) -> PluginResult {
    let owner = PluginId::of::<EventPlugin>();
    register_tell(router, KIND_EVENT, owner, mailbox)
}

pub(super) fn register_dispatch_routes(
    router: &mut MailboxRouter,
    mailbox: &Arc<AppMailbox>,
) -> PluginResult {
    let owner = PluginId::of::<RuntimeViewPlugin>();
    if inventory::iter::<DispatchRegistration>
        .into_iter()
        .next()
        .is_none()
    {
        return Ok(());
    }
    register_ask(router, crate::mailbox::DISPATCH_KIND, owner, mailbox)
}

pub(super) fn register_task_routes(
    router: &mut MailboxRouter,
    view: &RuntimeViewState,
) -> PluginResult {
    let Some(service) = view.runtime.plugin_state.get::<TaskService>() else {
        return Ok(());
    };
    let owner = PluginId::of::<kxed_runtime::task::TaskPlugin>();
    let notification_service = service.clone();
    router.register_tell(KIND_TASK_SETTLE, owner, move |envelope| {
        notification_service
            .accept_storage_notification(&envelope.payload)
            .map_err(|_| kxed_runtime::fabric::Reject::NoRoute)
    })?;
    // 发帧进程就是持有这次 attempt 的进程，handler 的检查点经 `KIND_TASK_PROGRESS` 送回它。
    let execute_service = service.clone();
    router.register_ask(KIND_TASK_EXECUTE, owner, move |envelope| {
        let service = execute_service.clone();
        Box::pin(async move {
            let accepted = match envelope.source {
                Some(source) => {
                    let coordinator = super::super::task_control::tag_of(source);
                    service
                        .accept_remote_execution_from(coordinator, envelope.payload)
                        .await
                }
                None => service.accept_remote_execution(envelope.payload).await,
            };
            accepted.map_err(|error| AskHandlerError::from(Bytes::from(error.to_string())))
        })
    })?;
    let handoff_service = service.clone();
    router.register_ask(KIND_TASK_CRON_SEEN_HANDOFF, owner, move |envelope| {
        let service = handoff_service.clone();
        Box::pin(async move {
            service
                .accept_seen_handoff(envelope.payload)
                .await
                .map_err(|error| AskHandlerError::from(Bytes::from(error.to_string())))
        })
    })?;
    // 跨进程控制面的接收端：没有它，业务只能在接纳 Task 的那个进程上读状态、读结果与取消，转发执行的检查点也送不回来。status 与 result 纯读，cancel 幂等，progress 重写同一份进度，重发安全。
    for (kind, op) in [
        (KIND_TASK_STATUS, TaskControlOperation::Status),
        (KIND_TASK_RESULT, TaskControlOperation::Result),
        (KIND_TASK_CANCEL, TaskControlOperation::Cancel),
        (KIND_TASK_PROGRESS, TaskControlOperation::Progress),
    ] {
        let control_service = service.clone();
        router.register_ask(kind, owner, move |envelope| {
            let service = control_service.clone();
            Box::pin(async move {
                service
                    .accept_task_control(op, envelope.payload)
                    .await
                    .map_err(|error| AskHandlerError::from(Bytes::from(error.to_string())))
            })
        })?;
    }
    // schedule 模板的接收端：没有它，运行期在单个进程注册的 schedule 只存在于那一个进程，HRW 选中的 owner 上没有 record，schedule 永不触发。
    let admit_service = service.clone();
    router.register_ask(KIND_TASK_CRON_ADMIT, owner, move |envelope| {
        let service = admit_service.clone();
        Box::pin(async move {
            service
                .accept_cron_admit(envelope.payload)
                .await
                .map_err(|error| AskHandlerError::from(Bytes::from(error.to_string())))
        })
    })?;
    // 取消的接收端：没有它，取消只停掉发起进程的 record，真正在触发的 owner 一直跑到进程重启。
    // drain 中的成员对它与其他 task kind 一样回 Busy，计入 unreachable；取消在它离开调度视图后收敛。
    let cancel_service = service.clone();
    router.register_ask(KIND_TASK_CRON_CANCEL, owner, move |envelope| {
        let service = cancel_service.clone();
        Box::pin(async move {
            service
                .accept_cron_cancel(envelope.payload)
                .await
                .map_err(|error| AskHandlerError::from(Bytes::from(error.to_string())))
        })
    })
}

fn register_tell(
    router: &mut MailboxRouter,
    kind: u16,
    owner: PluginId,
    mailbox: &Arc<AppMailbox>,
) -> PluginResult {
    let mailbox = mailbox.clone();
    router.register_tell(kind, owner, move |envelope| mailbox.route_tell(envelope))
}

fn register_connection_tell(
    router: &mut MailboxRouter,
    kind: u16,
    owner: PluginId,
    mailbox: &Arc<AppMailbox>,
) -> PluginResult {
    let presence = mailbox.presence.clone();
    let rejects = mailbox.connection_push_rejects.clone();
    let handler = mailbox.clone();
    router.register_admitted_tell(
        kind,
        owner,
        move |mode, phase, envelope| {
            let accepted = match &envelope.dest {
                kxed_runtime::fabric::Dest::User(uid) => presence.validate_local_delivery(uid),
                _ => Err(kxed_runtime::fabric::Reject::NoRoute),
            };
            if let Err(reject) = accepted {
                if mode.is_remote() && phase == AdmissionPhase::Commit {
                    rejects.record(reject);
                }
                return Err(reject);
            }
            Ok(AdmissionStatus::Queued)
        },
        move |envelope| handler.route_tell(envelope),
    )
}

fn register_ask(
    router: &mut MailboxRouter,
    kind: u16,
    owner: PluginId,
    mailbox: &Arc<AppMailbox>,
) -> PluginResult {
    let mailbox = mailbox.clone();
    router.register_ask(kind, owner, move |envelope| mailbox.on_ask(envelope))
}
