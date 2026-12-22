use super::{
    as_checked_viewer, forward::gone_response_body, guard_viewer, placement::Locality,
    runtime_app_error, with_turn_auth_caches, CommandTasks,
};
use kxed_core::{AppErr, Ws};
use kxed_livecell::{
    ClientKind, ClientMessage, ConnectOutcome, ConnectedPage, LivecellRuntime, Viewer,
};
use std::ops::ControlFlow;
use std::sync::Arc;

pub(crate) mod absence;
mod access;
mod appended;
mod channels;
mod chunks;
mod forward_slot;
mod frames;
pub(crate) mod lease;
mod proxy;
pub(crate) mod rebind;
mod rejection;
#[cfg(test)]
mod tests;
mod turn;

pub(crate) use channels::{ChannelReceiver, ChannelRegistration, LivecellChannels};
pub(crate) use chunks::{frames_with, PROXY_THRESHOLD};
pub(crate) use forward_slot::ForwardSlot;
use frames::{decode_frame_bytes, frame_slice, send, send_bytes};
pub(crate) use frames::{frame_bytes, validate_limits};
pub(crate) use rejection::{Echo, Echoed};

pub(super) async fn websocket(
    mut socket: Ws,
    runtime: Arc<LivecellRuntime>,
    forward_slot: Arc<ForwardSlot>,
) -> Result<(), AppErr> {
    let Some(frame) = socket.recv().await? else {
        return Ok(());
    };
    let raw = frame_bytes(frame);
    let message = match decode_frame_bytes(runtime.as_ref(), &raw) {
        Ok(decoded) => decoded.into_message(),
        Err(error) => {
            tracing::warn!(
                target: "kxed::livecell",
                status = error.status().as_u16(),
                reason = "bad_frame",
                error = %error,
                "livecell websocket frame rejected"
            );
            return Err(error);
        }
    };
    // 连接的 viewer 由首帧回显的页面 guard 决定，之后各帧都按这个 viewer 比对页面；认证存储不可用时与 access 的 503 一样按断线处理，浏览器退避重连。
    let viewer = match guard_viewer(socket.request_context(), message.guard.as_deref()) {
        Ok(viewer) => viewer.with_client_ip(socket.client_ip()),
        Err(error) => {
            tracing::warn!(
                target: "kxed::livecell",
                page = %message.page,
                status = error.status().as_u16(),
                reason = "guard_rejected",
                error = %error,
                "livecell websocket guard rejected"
            );
            return Err(error);
        }
    };
    let echo = Echo::new(&message.page, message.revision, &message.event_id);
    let (viewer, checked) = with_turn_auth_caches(async {
        access::Access::new(&socket, &viewer)
            .authorize(&socket, runtime.as_ref(), echo)
            .await?;
        let checked = access::identity(&socket, &viewer);
        let viewer = match crate::livecell::procedures::HostProcedures::app_state_of(&runtime) {
            Some(state) => {
                crate::livecell::viewer_grants::enrich_viewer(&state, viewer, checked.as_deref())
                    .await
            }
            None => viewer,
        };
        Ok::<_, AppErr>((viewer, checked))
    })
    .await?;
    let scope = viewer.clone();
    let commands = forward_slot.commands.clone();
    let scoped = runtime.clone();
    as_checked_viewer(&scoped, &scope, checked.as_deref(), async move {
        if let Some(forward) = forward_slot.get() {
            match forward.locate(&message.page) {
                Locality::Foreign(owner) => {
                    return Box::pin(proxy::run(
                        socket, runtime, forward, owner, viewer, message, raw,
                    ))
                    .await;
                }
                // recovery 开启时本机未命中的死 page 转成一条可回显的 Remount 帧：发完即正常关闭，浏览器带表单态原地重挂。
                Locality::Gone if forward.is_recovery_enabled() => {
                    let body = gone_response_body(
                        &message.page,
                        message.revision,
                        Some(&message.event_id),
                    );
                    return chunks::send_body(&socket, runtime.as_ref(), &body)
                        .await
                        .map(drop);
                }
                // 放置视图尚未验证到可以宣告缺席：直接关闭，浏览器按退避重连。
                Locality::Unsettled => {
                    tracing::warn!(
                        target: "kxed::livecell",
                        page = %message.page,
                        reason = "placement_unsettled",
                        "livecell websocket closed: placement view unsettled"
                    );
                    return Ok(());
                }
                _ => {}
            }
        }
        // 每个连接只装箱一次，留出 Cedar 的求值栈空间，避免逐帧分配。
        Box::pin(local_websocket(
            socket,
            runtime,
            forward_slot,
            &commands,
            viewer,
            message,
        ))
        .await
    })
    .await
}

/// 本地路径：在本机 runtime 上附着并运行帧循环；死 page 按 recovery 开关回 Remount 或 page_gone。
async fn local_websocket(
    socket: Ws,
    runtime: Arc<LivecellRuntime>,
    forward_slot: Arc<ForwardSlot>,
    commands: &CommandTasks,
    viewer: Viewer,
    message: ClientMessage,
) -> Result<(), AppErr> {
    // recovery 开启后死 page 的 connect 会拿到一条合成 Remount 帧，关闭时回 page_gone；两者都发完即正常关闭，后者让浏览器停止对死 page 的无限重连。
    let (page, revision, event_id) = (
        message.page.clone(),
        message.revision,
        message.event_id.clone(),
    );
    let ack = kxed_livecell::is_command_ack_requested(&message);
    let outcome = match with_turn_auth_caches(runtime.connect(message, &viewer)).await {
        Err(error) => {
            return rebind::send_connect_error(
                &socket,
                runtime.as_ref(),
                &page,
                revision,
                &event_id,
                error,
            )
            .await;
        }
        Ok(outcome) => outcome,
    };
    let connected = match outcome {
        ConnectOutcome::Remount(signal) => {
            return send(&socket, runtime.as_ref(), &signal).await.map(drop);
        }
        ConnectOutcome::Attached(connected) => connected,
        _ => return Ok(()),
    };
    let mut lease = rebind::ConnectionLease {
        runtime: runtime.clone(),
        session: connected.session.clone(),
        page: connected.page.clone(),
    };
    connected_loop(
        socket,
        runtime,
        forward_slot,
        commands,
        viewer,
        connected,
        &mut lease,
        ack,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn connected_loop(
    mut socket: Ws,
    runtime: Arc<LivecellRuntime>,
    forward_slot: Arc<ForwardSlot>,
    commands: &CommandTasks,
    viewer: Viewer,
    connected: ConnectedPage,
    lease: &mut rebind::ConnectionLease,
    ack: bool,
) -> Result<(), AppErr> {
    let mut page = connected.page;
    let mut session = connected.session;
    let mut receiver = connected.receiver;
    // 认证失效回执回显的是最近一条出站帧的 revision 与最近一条入站命令的 event_id。
    let mut revision = connected.response.revision;
    let mut event_id = connected.response.event_id.clone().unwrap_or_default();
    if send(&socket, runtime.as_ref(), &connected.response)
        .await?
        .is_break()
    {
        return Ok(());
    }
    // 本地连接的可达性由 socket 自身证明：不周期刷新 connection_seen，engine 会按「远端连接失联」的规则把一条完全健康的空闲连接连同 page 一起回收。
    // 下限只防止极小 ttl 把刷新变成热循环，必须始终短于它保护的 connection_idle_timeout。
    let period =
        (runtime.config().connection_idle_timeout / 3).max(std::time::Duration::from_millis(10));
    let mut keepalive = tokio::time::interval(period);
    keepalive.tick().await;
    let mut access = access::Access::new(&socket, &viewer);
    loop {
        tokio::select! {
            _ = keepalive.tick() => {
                let echo = Echo::new(&page, revision, &event_id);
                access.authorize(&socket, runtime.as_ref(), echo).await?;
                runtime
                    .touch_connection(&session, &page)
                    .map_err(runtime_app_error)?;
            }
            frame = socket.recv() => {
                let Some(frame) = frame? else {
                    return Ok(());
                };
                let bytes = frame_slice(&frame);
                if let Some(answered) = chunks::answer_probe(&socket, bytes).await {
                    if answered?.is_break() {
                        return Ok(());
                    }
                    continue;
                }
                let message = decode_frame_bytes(runtime.as_ref(), bytes)?;
                if message.kind == ClientKind::Connect {
                    event_id.clone_from(&message.event_id);
                    let state = rebind::RebindState {
                        access: &mut access,
                        page: &mut page,
                        session: &mut session,
                        receiver: &mut receiver,
                        revision: &mut revision,
                        lease,
                    };
                    if rebind::handle(&socket, &runtime, &forward_slot, &viewer, message.into_message(), state)
                        .await?
                        .is_break()
                    {
                        return Ok(());
                    }
                    continue;
                }
                if ack && chunks::send_ack(&socket, &message.event_id).await?.is_break() {
                    return Ok(());
                }
                event_id.clone_from(&message.event_id);
                let (msg_page, msg_revision) = (message.page.clone(), message.revision);
                let echo = Echo::new(&page, revision, &event_id);
                let kind = message.kind;
                let handled = with_turn_auth_caches(turn::scoped_frame(std::pin::pin!(Some(async {
                    access.activity(&socket, runtime.as_ref(), echo).await?;
                    runtime
                        .touch_connection(&session, &page)
                        .map_err(runtime_app_error)?;
                    appended::handle_with_frames(&socket, runtime.as_ref(), commands, message, &viewer)
                        .await
                }))))
                .await?;
                let ControlFlow::Continue(handled) = handled else {
                    return Ok(());
                };
                let encoded = match handled {
                    Ok(encoded) => encoded,
                    Err(kxed_livecell::RuntimeError::PageNotFound) => {
                        return rebind::send_page_gone(&socket, runtime.as_ref(), &msg_page, msg_revision, &event_id).await;
                    }
                    Err(error) => match echo.rejection(kind, &error) {
                        Some(body) => {
                            if chunks::send_body(&socket, runtime.as_ref(), &body).await?.is_break() {
                                return Ok(());
                            }
                            continue;
                        }
                        None => return Err(runtime_app_error(error)),
                    },
                };
                let response = &encoded.response;
                revision = response.revision;
                if response.page != page {
                    runtime
                        .transfer_connection(&session, &page, &response.page)
                        .map_err(runtime_app_error)?;
                    lease.page.clone_from(&response.page);
                    page.clone_from(&response.page);
                }
                if send_bytes(&socket, runtime.as_ref(), encoded.bytes).await?.is_break() {
                    return Ok(());
                }
            }
            push = receiver.recv() => match push {
                Ok(push) if !push.applies_to(&page) => {}
                Ok(push) if !push.is_lagged() => {
                    let echo = Echo::new(&page, revision, &event_id);
                    let response = with_turn_auth_caches(async {
                        access.authorize(&socket, runtime.as_ref(), echo).await?;
                        runtime
                            .touch_connection(&session, &page)
                            .map_err(runtime_app_error)?;
                        runtime
                            .push_response(&session, &page, &viewer, &push)
                            .await
                            .map_err(runtime_app_error)
                    })
                    .await?;
                    revision = response.revision;
                    if send(&socket, runtime.as_ref(), &response).await?.is_break() {
                        return Ok(());
                    }
                }
                Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                    let echo = Echo::new(&page, revision, &event_id);
                    let response = with_turn_auth_caches(async {
                        access.authorize(&socket, runtime.as_ref(), echo).await?;
                        runtime
                            .lagged_response(&session, &page, &viewer, &event_id)
                            .await
                            .map_err(runtime_app_error)
                    })
                    .await?;
                    revision = response.revision;
                    if send(&socket, runtime.as_ref(), &response).await?.is_break() {
                        return Ok(());
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Closed) => return Ok(()),
            }
        }
    }
}
