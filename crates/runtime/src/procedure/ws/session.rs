//! 一条 `/_rpc/ws` 连接的读循环：解析上行帧、为每个 `corr` 开一个写协程、取消与重新认证。

use super::frames::{self, ClientFrame, FrameInput};
use crate::procedure::registry::find_raw;
use crate::procedure::{
    self as procedure, BearerResolution, CallMeta, CallRequest, Capabilities, Credential, Frame,
    Origin, Session, WireOutput,
};
use futures_util::StreamExt;
use kxed_core::{AppErr, ConnectionSink, IdempotencyKeyHeader, StatusCode, Ws, WsFrame};
use std::collections::HashMap;
use std::sync::Arc;
use tokio::task::JoinHandle;

/// 每连接同时进行的调用上限：超出的 `corr` 回 `busy`，连接保持。
pub(crate) const MAX_CALLS_PER_CONNECTION: usize = 64;

/// 断线续订属于可靠推送，打开之前 `delivery = reliable` 的流在 WS 上启动失败。
pub const CAPABILITIES: Capabilities = Capabilities::WS;

pub(crate) async fn serve(mut ws: Ws, capabilities: Capabilities) -> Result<(), AppErr> {
    let mut credential: Option<Credential> = match ws.bearer_token().map(Arc::<str>::from) {
        Some(token) => Some(resolve_bearer(&ws, token).await?),
        None => None,
    };
    let sink = Arc::clone(ws.sink());
    let ctx = ws.ctx().clone();
    let client_ip = ws.client_ip();
    let mut calls: HashMap<u64, JoinHandle<()>> = HashMap::new();
    loop {
        let Some(frame) = ws.recv().await? else {
            break;
        };
        let message = match decode(frame) {
            Ok(message) => message,
            Err(error) => {
                let _ = sink
                    .send_text_wait(frames::encode_error(0, &error).into())
                    .await;
                continue;
            }
        };
        match message {
            ClientFrame::Call {
                corr,
                name,
                input,
                idempotency_key,
                api_version,
                confirmation,
                resume_from,
                resume_epoch,
                ack_open,
            } => {
                calls.retain(|_, task| !task.is_finished());
                if calls.contains_key(&corr) {
                    let error = busy("corr is already running");
                    let _ = sink
                        .send_text_wait(frames::encode_error(corr, &error).into())
                        .await;
                    continue;
                }
                if calls.len() >= MAX_CALLS_PER_CONNECTION {
                    let error = busy("the connection reached its concurrent call limit");
                    let _ = sink
                        .send_text_wait(frames::encode_error(corr, &error).into())
                        .await;
                    continue;
                }
                let idempotency_key = match idempotency_key
                    .as_deref()
                    .map(IdempotencyKeyHeader::check_client_key)
                    .transpose()
                {
                    Ok(key) => key.map(Arc::<str>::from),
                    Err(error) => {
                        let _ = sink
                            .send_text_wait(frames::encode_error(corr, &error).into())
                            .await;
                        continue;
                    }
                };
                let session = Session::open(
                    ctx.clone(),
                    Origin::Remote { client_ip },
                    credential.clone(),
                    capabilities,
                )?;
                let meta = CallMeta {
                    idempotency_key,
                    api_version,
                    confirmation: confirmation.map(Into::into),
                    transport: "ws",
                };
                let (input, input_omitted) = match input {
                    FrameInput::Omitted => (serde_json::Value::Null, true),
                    FrameInput::Present(value) => (value, false),
                };
                let request = CallRequest::new(name, input)
                    .with_omitted_input(input_omitted)
                    .with_meta(meta)
                    .resume_from(resume_from)
                    .resume_epoch(resume_epoch);
                let task = tokio::spawn(run_call(
                    Arc::clone(&sink),
                    session,
                    corr,
                    request,
                    ack_open,
                ));
                calls.insert(corr, task);
            }
            ClientFrame::Cancel { corr } => {
                if let Some(task) = calls.remove(&corr) {
                    task.abort();
                }
            }
            ClientFrame::Auth { bearer } => {
                match resolve_bearer(&ws, Arc::from(bearer.as_str())).await {
                    Ok(resolved) => {
                        if !same_principal(
                            credential.as_ref(),
                            ctx.identity().as_deref(),
                            &resolved,
                        ) {
                            for (_, task) in calls.drain() {
                                task.abort();
                            }
                        }
                        credential = Some(resolved);
                    }
                    Err(error) => {
                        let _ = sink
                            .send_text_wait(frames::encode_error(0, &error).into())
                            .await;
                    }
                }
            }
        }
    }
    for (_, task) in calls {
        task.abort();
    }
    Ok(())
}

async fn run_call(
    sink: Arc<dyn ConnectionSink>,
    session: Session,
    corr: u64,
    request: CallRequest,
    ack_open: bool,
) {
    let kind = find_raw(&request.name)
        .filter(|_| ack_open)
        .map(|registration| registration.descriptor.kind);
    let mut stream = match session.call(request).await {
        Ok(output) => {
            // 只在准入通过且确实是流时告知类型，与 SSE 只给流响应带 `X-Kxed-Kind` 一致：一元结果没有可重订的东西。
            if let (WireOutput::Stream(_), Some(kind)) = (&output, kind) {
                if sink
                    .send_text_wait(frames::encode_open(corr, kind).into())
                    .await
                    .is_err()
                {
                    return;
                }
            }
            procedure::frames(output).boxed()
        }
        Err(error) => futures_util::stream::iter([Frame::Error(Box::new(error))]).boxed(),
    };
    while let Some(frame) = stream.next().await {
        if sink
            .send_text_wait(frames::encode(corr, &frame).into())
            .await
            .is_err()
        {
            return;
        }
    }
}

/// Bearer 经与 HTTP `Authorization: Bearer` 同一个 `BearerResolution` 换成会话凭据并绑定连接 `Uid`；支持在同源 Cookie 升级之后切换 Bearer，也支持连接中途轮换新 token。
async fn resolve_bearer(ws: &Ws, token: Arc<str>) -> Result<Credential, AppErr> {
    let Some(resolution) = ws.ctx().state::<BearerResolution>() else {
        return Err(AppErr::wiring(
            "Bearer credentials on /_rpc/ws need a plugin that publishes BearerResolution, such as AuthPlugin",
        ));
    };
    let identity = resolution.resolve(token).await?;
    ws.sink().bind(identity.uid())?;
    Ok(Credential {
        guard: identity.guard().clone(),
        auth_session: Arc::from(identity.auth_session().unwrap_or(identity.subject())),
        subject: Arc::from(identity.subject()),
        tenant: identity.tenant().map(Arc::from),
    })
}

fn decode(frame: WsFrame) -> Result<ClientFrame, AppErr> {
    let bytes = match frame {
        WsFrame::Text(text) => text.as_bytes().to_vec(),
        WsFrame::Binary(bytes) => bytes.to_vec(),
    };
    let text = String::from_utf8(bytes).map_err(|_| bad_frame("the frame is not UTF-8"))?;
    serde_json::from_str(&text).map_err(|_| bad_frame("the frame is not a valid /_rpc/ws message"))
}

fn bad_frame(message: &str) -> AppErr {
    AppErr::new(StatusCode::BAD_REQUEST, message).with_code("rpc_invalid_frame")
}

fn same_principal(
    previous: Option<&Credential>,
    ambient: Option<&kxed_core::Identity>,
    next: &Credential,
) -> bool {
    match previous {
        Some(prev) => {
            prev.guard == next.guard && prev.subject == next.subject && prev.tenant == next.tenant
        }
        None => ambient.is_none_or(|who| {
            *who.guard() == next.guard
                && who.subject() == &*next.subject
                && who.tenant() == next.tenant.as_deref()
        }),
    }
}

fn busy(message: &str) -> AppErr {
    AppErr::new(StatusCode::SERVICE_UNAVAILABLE, message).with_code("busy")
}
