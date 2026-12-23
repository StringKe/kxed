//! 上传端点：申报大小与归址先于读 body，凭据校验与字节预算先于把字节留在内存里。

mod cleanup;
#[cfg(feature = "livecell-object-store")]
pub(super) mod direct;
mod handler;
pub(crate) mod headers;

use super::super::forward::{
    gone_response_body, Admission, LcOp, LcReply, LcUploadAuth, LcUploadCommit,
    LcUploadCredentials, LivecellForward,
};
use super::super::placement::Locality;
use super::super::{as_viewer, runtime_error_response};
use super::reply::remount_reply;
use super::{
    admit, failure_response, peer_addr, proxied_client, rejection_response, retry_after,
    status_with_cookie, Caller,
};
use crate::livecell::mesh::OwnerId;
use axum::extract::Request;
use axum::http::StatusCode;
use axum::response::IntoResponse;
pub(super) use cleanup::UploadTasks;
use cleanup::{Ticket, UploadCleanup};
use handler::{import_url, receive, run_handler, HandlerRun, Payload, MAX_IMPORT_BODY_BYTES};
use headers::{declared_length, import_credentials, upload_credentials};
use kxed_core::{AppCtx, AppErr};
use kxed_livecell::{LivecellRuntime, RuntimeError, UploadCredentials, UploadedFile, Viewer};
use std::sync::Arc;

/// 上传路由收到的是哪一种请求。
#[derive(Clone, Copy)]
pub(super) enum Incoming {
    File,
    Import,
}

pub(super) async fn upload(
    runtime: &LivecellRuntime,
    forward: Option<Arc<LivecellForward>>,
    tasks: &UploadTasks,
    ctx: AppCtx,
    request: Request,
    incoming: Incoming,
) -> axum::response::Response {
    let headers = request.headers().clone();
    let peer = peer_addr(request.extensions());
    let parsed = match incoming {
        Incoming::File => upload_credentials(&headers),
        Incoming::Import => import_credentials(&headers),
    };
    let credentials = match parsed {
        Ok(credentials) => credentials,
        Err(()) => return runtime_error_response(RuntimeError::InvalidUpload),
    };
    let guard = headers
        .get("x-kxed-guard")
        .and_then(|value| value.to_str().ok());
    let request_viewer = match crate::livecell::viewer_grants::ctx_viewer_async(&ctx, guard).await {
        Ok(viewer) => viewer,
        Err(error) => return error.into_response(),
    };
    // 准入闸只覆盖到字节预留成功：此后读 body 与 handler 由 max_in_flight_uploads 与字节预算约束，慢存储不占用与命令共用的准入名额。
    let admission = match forward.as_ref() {
        Some(forward) => {
            let caller = Caller {
                client: proxied_client(request.extensions()),
                viewer: &request_viewer,
                peer,
            };
            match admit(forward, caller).await {
                Ok(admission) => Some(admission),
                Err(rejected) => return rejection_response(&rejected),
            }
        }
        None => None,
    };
    let (limit, resource) = match incoming {
        Incoming::File => (runtime.config().max_upload_bytes, "upload_bytes"),
        Incoming::Import => (MAX_IMPORT_BODY_BYTES, "import_bytes"),
    };
    // 申报大小是读字节前可判断的容量依据：缺 Content-Length 的分块上传先按 411 拒绝，超限按 413 拒绝。
    let declared = match declared_length(&headers) {
        Some(declared) if declared <= limit => declared,
        Some(_) => return runtime_error_response(RuntimeError::ResourceLimit { resource, limit }),
        None => {
            return AppErr::new(
                StatusCode::LENGTH_REQUIRED,
                "Content-Length header is required",
            )
            .with_code("livecell_length_required")
            .into_response()
        }
    };
    let body = Body {
        credentials,
        declared,
        request,
        admission,
        incoming,
    };
    as_viewer(runtime, &request_viewer, async {
        let Some(forward) = forward else {
            return local_upload(runtime, tasks, body, &request_viewer).await;
        };
        match forward.locate(&body.credentials.page) {
            Locality::Local => local_upload(runtime, tasks, body, &request_viewer).await,
            Locality::Gone => upload_gone_response(runtime, &body.credentials),
            Locality::Unsettled => retry_after(StatusCode::SERVICE_UNAVAILABLE),
            Locality::Foreign(node) => {
                forwarded_upload(runtime, &forward, tasks, (node, body), &request_viewer).await
            }
        }
    })
    .await
}

/// 已通过申报检查、尚未读取的上传请求。
struct Body {
    credentials: UploadCredentials,
    declared: usize,
    request: Request,
    admission: Option<Admission>,
    incoming: Incoming,
}

impl Body {
    /// 写进存储的字节数上限：转存的文件体积由应用在下载时判定，这里没有申报值。
    fn file_bytes(&self) -> usize {
        match self.incoming {
            Incoming::File => self.declared,
            Incoming::Import => 0,
        }
    }
}

/// 外来 page 的上传三段式（plugins/livecell/engine/docs/LIVECELL.md 第 8.2 节）：owner 校验凭据并挂票据，本机执行 handler 写共享存储，最后回 owner 二次校验。
/// 文件字节不经过 mesh，mesh 上只传凭据、票据与 UploadedFile 摘要。
async fn forwarded_upload(
    runtime: &LivecellRuntime,
    forward: &Arc<LivecellForward>,
    tasks: &UploadTasks,
    (node, body): (OwnerId, Body),
    viewer: &Viewer,
) -> axum::response::Response {
    let Ok(nonce) = runtime.upload_nonce() else {
        return retry_after(StatusCode::SERVICE_UNAVAILABLE);
    };
    let auth = match serde_json::to_vec(&LcUploadAuth {
        credentials: LcUploadCredentials::from(&body.credentials),
        size: body.file_bytes(),
        nonce: nonce.clone(),
        direct: false,
        import: matches!(body.incoming, Incoming::Import),
    }) {
        Ok(payload) => payload,
        Err(_) => return retry_after(StatusCode::SERVICE_UNAVAILABLE),
    };
    // owner 可能已签票而回复没到：申请失败、超时或请求被取消都由 cleanup 按 nonce 归还。
    let remote = Ticket::Remote {
        forward: forward.clone(),
        node,
        nonce,
    };
    let mut cleanup = UploadCleanup::new(runtime, tasks, viewer, remote);
    let reply = forward
        .ask_owner(node, LcOp::UploadAuth, viewer, auth.into())
        .await;
    if let Ok((reply, _)) = &reply {
        forward.record_reply(LcOp::UploadAuth, reply);
    }
    let ticket = match reply {
        Ok((
            LcReply::Inline {
                http_status: 200, ..
            },
            body,
        )) => match decode_ticket(&body) {
            Some(ticket) => ticket,
            None => return retry_after(StatusCode::SERVICE_UNAVAILABLE),
        },
        Ok((LcReply::Missing, _)) => {
            cleanup.ticket_consumed();
            return upload_gone_response(runtime, &body.credentials);
        }
        // owner 的 4xx 是对这次上传的终局结论，原样返回，避免转成 503 让浏览器无限重试。
        Ok((LcReply::Inline { http_status, .. }, body)) => {
            cleanup.ticket_consumed();
            return owner_verdict(http_status, body);
        }
        Ok(_) => return retry_after(StatusCode::SERVICE_UNAVAILABLE),
        Err(failure) => return failure_response(forward, LcOp::UploadAuth, &failure),
    };
    let uploaded = match written(runtime, tasks, &cleanup, body, viewer).await {
        Ok(uploaded) => uploaded,
        Err(response) => return *response,
    };
    commit(forward, node, ticket, uploaded, viewer, cleanup).await
}

/// 读 body 与 handler 段：预算在读 body 之前预留，handler 写下的文件经 cleanup 的槽位兜底删除。
async fn written(
    runtime: &LivecellRuntime,
    tasks: &UploadTasks,
    cleanup: &UploadCleanup,
    body: Body,
    viewer: &Viewer,
) -> Result<UploadedFile, Box<axum::response::Response>> {
    let Body {
        credentials,
        declared,
        request,
        admission,
        incoming,
    } = body;
    let (bytes, reservation) = receive(runtime, request, declared, admission).await?;
    let (credentials, payload) = match incoming {
        Incoming::Import => (credentials, Payload::Url(import_url(&bytes)?)),
        // 浏览器申报的类型不可信：UploadHandler 拿到的是按内容判定的类型，与 `Multipart::next_part` 同一判定。
        Incoming::File => {
            let content_type = kxed_core::detect_mime(&bytes).to_owned();
            let credentials = UploadCredentials {
                content_type,
                ..credentials
            };
            (credentials, Payload::Bytes(bytes))
        }
    };
    let run = HandlerRun {
        credentials,
        payload,
        reservation,
        written: cleanup.written_slot(),
    };
    run_handler(runtime, &tasks.tasks, viewer, run)
        .await
        .map_err(|error| Box::new(runtime_error_response(error)))
}

async fn commit(
    forward: &Arc<LivecellForward>,
    node: OwnerId,
    ticket: u64,
    uploaded: UploadedFile,
    viewer: &Viewer,
    mut cleanup: UploadCleanup,
) -> axum::response::Response {
    let commit = match serde_json::to_vec(&LcUploadCommit {
        ticket,
        uploaded: uploaded.clone(),
    }) {
        Ok(payload) => payload,
        Err(_) => return retry_after(StatusCode::SERVICE_UNAVAILABLE),
    };
    let reply = forward
        .ask_owner(node, LcOp::UploadCommit, viewer, commit.into())
        .await;
    if let Ok((reply, _)) = &reply {
        forward.record_reply(LcOp::UploadCommit, reply);
        cleanup.ticket_consumed();
    }
    match reply {
        Ok((
            LcReply::Inline {
                http_status: 200, ..
            },
            _,
        )) => {
            cleanup.delivered();
            (StatusCode::OK, axum::Json(uploaded)).into_response()
        }
        // 票据已随 TTL 或 page 回收消失，而 handler 已写完字节：返回 raced，不诱导重试上传。
        Ok((LcReply::Missing, _)) => runtime_error_response(RuntimeError::UploadRaced),
        // owner 判定 revision 冲突或凭据失效时返回 409/403，原样透传，不误报成 200。
        Ok((LcReply::Inline { http_status, .. }, body)) => owner_verdict(http_status, body),
        Ok(_) => retry_after(StatusCode::SERVICE_UNAVAILABLE),
        Err(failure) => failure_response(forward, LcOp::UploadCommit, &failure),
    }
}

fn owner_verdict(http_status: u16, body: bytes::Bytes) -> axum::response::Response {
    if body.is_empty() {
        let status = StatusCode::from_u16(http_status).unwrap_or(StatusCode::BAD_GATEWAY);
        let body = crate::livecell::error_response::error_body(
            status,
            "Livecell upload rejected by the page owner".to_owned(),
            None,
            None,
        );
        return status_with_cookie(http_status, bytes::Bytes::from(body), None);
    }
    status_with_cookie(http_status, body, None)
}

fn decode_ticket(body: &[u8]) -> Option<u64> {
    serde_json::from_slice::<serde_json::Value>(body)
        .ok()?
        .get("ticket")?
        .as_u64()
}

/// 本机 page 的三段式与转发路径同形：先按申报大小校验凭据挂票据，再预留字节并读 body，最后凭票据二次校验，凭据不匹配的请求不会先把 body 读入内存。
async fn local_upload(
    runtime: &LivecellRuntime,
    tasks: &UploadTasks,
    body: Body,
    request_viewer: &Viewer,
) -> axum::response::Response {
    let authorized = match body.incoming {
        Incoming::File => {
            runtime
                .upload_authorize(&body.credentials, request_viewer, body.file_bytes())
                .await
        }
        Incoming::Import => {
            runtime
                .upload_authorize_import(&body.credentials, request_viewer, None)
                .await
        }
    };
    let ticket = match authorized {
        Ok(ticket) => ticket,
        Err(RuntimeError::PageNotFound) => {
            return upload_gone_response(runtime, &body.credentials);
        }
        Err(error) => return runtime_error_response(error),
    };
    let cleanup = UploadCleanup::new(runtime, tasks, request_viewer, Ticket::Local(ticket));
    let uploaded = match written(runtime, tasks, &cleanup, body, request_viewer).await {
        Ok(uploaded) => uploaded,
        Err(response) => return *response,
    };
    match runtime
        .upload_commit(ticket, &uploaded, request_viewer)
        .await
    {
        Ok(()) => {
            cleanup.delivered();
            (StatusCode::OK, axum::Json(uploaded)).into_response()
        }
        Err(error) => runtime_error_response(error),
    }
}

/// 死 page 上传：recovery 开启时返回 200 + `Effect::Remount { reason: Gone }` 引导浏览器原地重挂并重传，关闭时返回 404 `page_gone`。
#[cfg_attr(not(feature = "livecell-object-store"), allow(dead_code))]
pub(super) fn upload_gone_response(
    runtime: &LivecellRuntime,
    credentials: &UploadCredentials,
) -> axum::response::Response {
    if runtime.is_recovery_enabled() {
        return remount_reply(
            StatusCode::OK,
            gone_response_body(&credentials.page, credentials.revision, None),
        );
    }
    runtime_error_response(RuntimeError::PageNotFound)
}
