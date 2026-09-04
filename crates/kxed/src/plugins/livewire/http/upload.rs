use super::super::forward::{
    LivewireForward, LwOp, LwReply, LwUploadAuth, LwUploadCommit, LwUploadCredentials,
};
use super::super::placement::Locality;
use super::super::{runtime_error_response, viewer};
use super::{admit, failure_response, rejection_response, retry_after};
use crate::AppCtx;
use axum::extract::Request;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use kxed_fabric::NodeId;
use kxed_livewire::LivewireRuntime;
use std::sync::Arc;

pub(super) async fn upload(
    runtime: &LivewireRuntime,
    forward: Option<Arc<super::super::forward::LivewireForward>>,
    ctx: AppCtx,
    request: Request,
) -> axum::response::Response {
    let headers = request.headers().clone();
    let credentials = match upload_credentials(&headers) {
        Ok(credentials) => credentials,
        Err(()) => return runtime_error_response(kxed_livewire::RuntimeError::InvalidUpload),
    };
    // 闸门必须在读 body 之前：上传是唯一带 max_upload_bytes 缓冲的写入端点，
    // 放它绕过准入就等于给每个未认证请求预留 32MiB。
    let _admission = match forward.as_ref() {
        Some(forward) => match admit(forward, &headers).await {
            Ok(admission) => Some(admission),
            Err(rejected) => return rejection_response(&rejected),
        },
        None => None,
    };
    let limit = runtime.config().max_upload_bytes;
    let bytes = match axum::body::to_bytes(request.into_body(), limit).await {
        Ok(bytes) => bytes.to_vec(),
        Err(_) => {
            return runtime_error_response(kxed_livewire::RuntimeError::ResourceLimit {
                resource: "upload_bytes",
                limit,
            })
        }
    };
    let identity = ctx.identity();
    let request_viewer = viewer(identity.as_deref());
    let Some(forward) = forward else {
        return local_upload(runtime, credentials, bytes, &request_viewer).await;
    };
    match forward.locate(&credentials.page) {
        Locality::Local => local_upload(runtime, credentials, bytes, &request_viewer).await,
        Locality::Gone => gone_signal(StatusCode::OK),
        Locality::Unsettled => retry_after(StatusCode::SERVICE_UNAVAILABLE),
        Locality::Foreign(node) => {
            forwarded_upload(runtime, &forward, node, credentials, bytes, &request_viewer).await
        }
    }
}

/// 外来 page 的上传三段式（final_design §3.5）：owner 校验凭据并挂票据，
/// 本机只执行 handler 段（handler 按合同写共享存储），最后回 owner 二次校验。
/// 字节永不过 mesh，mesh 上只走凭据、票据与 UploadedFile 摘要。
async fn forwarded_upload(
    runtime: &LivewireRuntime,
    forward: &Arc<LivewireForward>,
    node: NodeId,
    credentials: kxed_livewire::UploadCredentials,
    bytes: Vec<u8>,
    viewer: &kxed_livewire::Viewer,
) -> axum::response::Response {
    let auth = match serde_json::to_vec(&LwUploadAuth {
        credentials: LwUploadCredentials::from(&credentials),
        size: bytes.len(),
    }) {
        Ok(payload) => payload,
        Err(_) => return retry_after(StatusCode::SERVICE_UNAVAILABLE),
    };
    let ticket = match forward
        .ask_owner(node, LwOp::UploadAuth, viewer, auth.into())
        .await
    {
        Ok((
            LwReply::Inline {
                http_status: 200, ..
            },
            body,
        )) => {
            forward.record_ok(LwOp::UploadAuth);
            match decode_ticket(&body) {
                Some(ticket) => ticket,
                None => return retry_after(StatusCode::SERVICE_UNAVAILABLE),
            }
        }
        Ok((LwReply::Missing, _)) => {
            return runtime_error_response(kxed_livewire::RuntimeError::PageNotFound)
        }
        Ok(_) => return retry_after(StatusCode::SERVICE_UNAVAILABLE),
        Err(failure) => return failure_response(forward, LwOp::UploadAuth, &failure),
    };
    let uploaded = match runtime.upload_via_handler(credentials, bytes, viewer).await {
        Ok(uploaded) => uploaded,
        Err(error) => return runtime_error_response(error),
    };
    let commit = match serde_json::to_vec(&LwUploadCommit {
        ticket,
        uploaded: uploaded.clone(),
    }) {
        Ok(payload) => payload,
        Err(_) => return retry_after(StatusCode::SERVICE_UNAVAILABLE),
    };
    match forward
        .ask_owner(node, LwOp::UploadCommit, viewer, commit.into())
        .await
    {
        Ok((LwReply::Inline { .. }, _)) => {
            forward.record_ok(LwOp::UploadCommit);
            (StatusCode::OK, axum::Json(uploaded)).into_response()
        }
        // 票据已随 TTL 或 page 回收消失，而 handler 已写完字节：raced 语义，
        // 不诱导重试上传。
        Ok((LwReply::Missing, _)) => {
            runtime_error_response(kxed_livewire::RuntimeError::UploadRaced)
        }
        Ok(_) => retry_after(StatusCode::SERVICE_UNAVAILABLE),
        Err(failure) => failure_response(forward, LwOp::UploadCommit, &failure),
    }
}

fn decode_ticket(body: &[u8]) -> Option<u64> {
    serde_json::from_slice::<serde_json::Value>(body)
        .ok()?
        .get("ticket")?
        .as_u64()
}

async fn local_upload(
    runtime: &LivewireRuntime,
    credentials: kxed_livewire::UploadCredentials,
    bytes: Vec<u8>,
    request_viewer: &kxed_livewire::Viewer,
) -> axum::response::Response {
    match runtime.upload(credentials, bytes, request_viewer).await {
        Ok(uploaded) => (StatusCode::OK, axum::Json(uploaded)).into_response(),
        Err(error) => runtime_error_response(error),
    }
}

fn gone_signal(status: StatusCode) -> axum::response::Response {
    (
        status,
        [("content-type", "application/json; charset=utf-8")],
        super::super::forward::upload_gone_body(),
    )
        .into_response()
}

fn upload_credentials(
    headers: &axum::http::HeaderMap,
) -> Result<kxed_livewire::UploadCredentials, ()> {
    let text = |name: &'static str| {
        headers
            .get(name)
            .and_then(|value| value.to_str().ok())
            .filter(|value| !value.is_empty())
            .ok_or(())
    };
    Ok(kxed_livewire::UploadCredentials {
        page: text("x-kxed-page")?.to_string(),
        connection: text("x-kxed-connection")?.to_string(),
        csrf: text("x-kxed-csrf")?.to_string(),
        revision: text("x-kxed-revision")?.parse().map_err(|_| ())?,
        field: percent_decode(text("x-kxed-upload-field")?)?,
        name: percent_decode(text("x-kxed-upload-name")?)?,
        content_type: percent_decode(
            headers
                .get("x-kxed-upload-type")
                .and_then(|value| value.to_str().ok())
                .unwrap_or(""),
        )?,
    })
}

fn percent_decode(value: &str) -> Result<String, ()> {
    let bytes = value.as_bytes();
    let mut output = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            if index + 2 >= bytes.len() {
                return Err(());
            }
            let high = hex(bytes[index + 1]).ok_or(())?;
            let low = hex(bytes[index + 2]).ok_or(())?;
            output.push(high * 16 + low);
            index += 3;
        } else {
            output.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(output).map_err(|_| ())
}

fn hex(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}
