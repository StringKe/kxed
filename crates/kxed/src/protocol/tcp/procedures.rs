//! 业务 TCP 上的 procedure 适配器：首帧 `auth`（Bearer），之后每帧一个调用，回帧是 `kxed-runtime::procedure` 的 `Frame`。
//! 帧是 CBOR，形状与 `/_rpc/ws` 相同：`{corr, kind, name, input, ..}` 与 `{corr, kind, payload, seq}`。

use super::Tcp;
use crate::AppErr;
use bytes::Bytes;
use futures_util::StreamExt;
use kxed_runtime::procedure::{
    BearerResolution, CallMeta, CallRequest, Capabilities, Credential, Frame, Origin, Session,
};
use serde::Deserialize;
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::sync::Arc;
use tokio::task::JoinHandle;

/// 单条连接同时在跑的调用数，与 WS 适配器一致。
pub(crate) const MAX_CALLS_PER_CONNECTION: usize = 64;
const CAPABILITIES: Capabilities = Capabilities::TCP;

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum ClientFrame {
    /// 首帧携带 Bearer；不带时之后的调用是匿名，能调 `public` 的 procedure。
    Auth {
        #[serde(default)]
        bearer: Option<String>,
    },
    Call {
        corr: u64,
        name: String,
        #[serde(default)]
        input: Value,
        #[serde(default)]
        idempotency_key: Option<String>,
        #[serde(default)]
        api_version: Option<u32>,
        #[serde(default)]
        confirmation: Option<String>,
        #[serde(default)]
        resume_from: Option<u64>,
        #[serde(default)]
        resume_epoch: Option<String>,
    },
    Cancel {
        corr: u64,
    },
}

/// `TcpService::procedures()` 的 handler：首帧认证，之后按 `corr` 并发执行，回帧按到达顺序写出。
pub(crate) async fn serve(mut socket: Tcp) -> Result<(), AppErr> {
    let Some(first) = socket.recv().await? else {
        return Ok(());
    };
    let mut credential = match decode(&first)? {
        ClientFrame::Auth { bearer } => {
            authenticate(socket.as_ref(), &socket.sink(), bearer.as_deref()).await?
        }
        ClientFrame::Call { .. } | ClientFrame::Cancel { .. } => {
            return Err(AppErr::bad_request(
                "the first TCP frame must be `auth`; the next calls may be anonymous or carry a bearer",
            ));
        }
    };
    let ctx = socket.as_ref().clone();
    let client_ip = socket.peer_addr().map(|addr| addr.ip());
    let sink = socket.sink();
    let mut calls: HashMap<u64, JoinHandle<()>> = HashMap::new();
    // 连接结束时在途调用随连接一起结束：`?` 退出循环后统一 abort，不留孤儿任务继续写已关闭的 sink。
    let result: Result<(), AppErr> = async {
        loop {
            match decode(&socket.recv().await?.ok_or_else(disconnected)?)? {
                ClientFrame::Auth { bearer } => {
                    let next =
                        authenticate(socket.as_ref(), &socket.sink(), bearer.as_deref()).await?;
                    if !same_principal(credential.as_ref(), next.as_ref()) {
                        for (_, task) in calls.drain() {
                            task.abort();
                        }
                    }
                    credential = next;
                }
                ClientFrame::Cancel { corr } => {
                    if let Some(task) = calls.remove(&corr) {
                        task.abort();
                    }
                }
                ClientFrame::Call {
                    corr,
                    name,
                    input,
                    idempotency_key,
                    api_version,
                    confirmation,
                    resume_from,
                    resume_epoch,
                } => {
                    calls.retain(|_, task| !task.is_finished());
                    if calls.contains_key(&corr) {
                        refuse(&sink, corr, "corr is already running");
                        continue;
                    }
                    if calls.len() >= MAX_CALLS_PER_CONNECTION {
                        refuse(
                            &sink,
                            corr,
                            "the connection reached its concurrent call limit",
                        );
                        continue;
                    }
                    let idempotency_key = match idempotency_key
                        .as_deref()
                        .map(kxed_core::IdempotencyKeyHeader::check_client_key)
                        .transpose()
                    {
                        Ok(key) => key.map(Arc::from),
                        Err(error) => {
                            let _ = encode(corr, &Frame::Error(Box::new(error)))
                                .map(|bytes| sink.send_bytes(bytes));
                            continue;
                        }
                    };
                    let session = Session::open(
                        ctx.clone(),
                        Origin::Remote { client_ip },
                        credential.clone(),
                        CAPABILITIES,
                    )?;
                    let meta = CallMeta {
                        idempotency_key,
                        api_version,
                        confirmation: confirmation.map(Arc::from),
                        transport: "tcp",
                    };
                    let request = CallRequest::new(name, input)
                        .with_meta(meta)
                        .resume_from(resume_from)
                        .resume_epoch(resume_epoch);
                    calls.insert(
                        corr,
                        tokio::spawn(run_call(Arc::clone(&sink), session, corr, request)),
                    );
                }
            }
        }
    }
    .await;
    for (_, task) in calls {
        task.abort();
    }
    result
}

async fn authenticate(
    ctx: &kxed_core::AppCtx,
    sink: &Arc<dyn kxed_core::ConnectionSink>,
    bearer: Option<&str>,
) -> Result<Option<Credential>, AppErr> {
    let Some(token) = bearer.filter(|token| !token.trim().is_empty()) else {
        let _ = sink.unbind();
        return Ok(None);
    };
    let Some(resolution) = ctx.state::<BearerResolution>() else {
        return Err(AppErr::wiring(
            "a TCP `auth` frame needs AuthPlugin; register it to accept bearers",
        ));
    };
    let identity = resolution.resolve(Arc::from(token)).await?;
    sink.bind(identity.uid())?;
    Ok(Some(Credential {
        guard: identity.guard().clone(),
        auth_session: Arc::from(identity.auth_session().unwrap_or(identity.subject())),
        subject: Arc::from(identity.subject()),
        tenant: identity.tenant().map(Arc::from),
    }))
}

fn same_principal(previous: Option<&Credential>, next: Option<&Credential>) -> bool {
    match (previous, next) {
        (None, None) => true,
        (Some(a), Some(b)) => a.guard == b.guard && a.subject == b.subject && a.tenant == b.tenant,
        _ => false,
    }
}

async fn run_call(
    sink: Arc<dyn kxed_core::ConnectionSink>,
    session: Session,
    corr: u64,
    request: CallRequest,
) {
    let mut frames = session.frames(request).await;
    while let Some(frame) = frames.next().await {
        let Ok(bytes) = encode(corr, &frame) else {
            break;
        };
        if sink.send_bytes(bytes).is_err() {
            break;
        }
    }
}

fn refuse(sink: &Arc<dyn kxed_core::ConnectionSink>, corr: u64, message: &str) {
    let frame = Frame::Error(Box::new(AppErr::new(
        axum::http::StatusCode::TOO_MANY_REQUESTS,
        message,
    )));
    if let Ok(bytes) = encode(corr, &frame) {
        let _ = sink.send_bytes(bytes);
    }
}

fn disconnected() -> AppErr {
    AppErr::new(
        axum::http::StatusCode::BAD_REQUEST,
        "the TCP connection ended",
    )
}

fn decode(bytes: &Bytes) -> Result<ClientFrame, AppErr> {
    kxed_core::__private::decode_cbor(bytes)
        .ok_or_else(|| AppErr::bad_request("the TCP frame is not valid CBOR"))
}

fn encode(corr: u64, frame: &Frame) -> Result<Bytes, AppErr> {
    let mut body = Map::new();
    body.insert("corr".to_owned(), Value::from(corr));
    body.insert("kind".to_owned(), Value::from(frame.kind()));
    if let Some(payload) = frame.payload() {
        body.insert("payload".to_owned(), payload);
    }
    if let Some(seq) = frame.seq() {
        body.insert("seq".to_owned(), Value::from(seq));
    }
    if let Some(epoch) = frame.epoch() {
        body.insert("epoch".to_owned(), Value::from(epoch));
    }
    let out = kxed_core::__private::encode_cbor_into(
        &Value::Object(body),
        Vec::new(),
        kxed_runtime::fabric::MAX_PAYLOAD,
    )
    .map_err(|_| AppErr::internal("the TCP reply exceeds the frame limit"))?;
    Ok(Bytes::from(out))
}
