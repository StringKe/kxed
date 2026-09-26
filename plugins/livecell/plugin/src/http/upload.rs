//! 上传端点：申报大小与归址先于读 body，凭据校验先于把字节留在内存里。

use super::super::forward::{
    LcOp, LcReply, LcUploadAuth, LcUploadCommit, LcUploadCredentials, LivecellForward,
};
use super::super::placement::Locality;
use super::super::{as_viewer, guard_viewer, runtime_error_response};
use super::{
    admit, failure_response, peer_addr, rejection_response, retry_after, status_with_cookie, Caller,
};
use crate::mesh::OwnerId;
use axum::extract::Request;
use axum::http::header::CONTENT_LENGTH;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use kxed_core::AppCtx;
use kxed_livecell::{LivecellRuntime, RuntimeError, UploadCredentials, UploadedFile, Viewer};
use std::sync::Arc;

pub(super) async fn upload(
    runtime: &LivecellRuntime,
    forward: Option<Arc<LivecellForward>>,
    ctx: AppCtx,
    request: Request,
) -> axum::response::Response {
    let headers = request.headers().clone();
    let peer = peer_addr(request.extensions());
    let credentials = match upload_credentials(&headers) {
        Ok(credentials) => credentials,
        Err(()) => return runtime_error_response(RuntimeError::InvalidUpload),
    };
    let guard = headers
        .get("x-kxed-guard")
        .and_then(|value| value.to_str().ok());
    let request_viewer = guard_viewer(ctx.request_context(), guard);
    // 闸门必须在读 body 之前：上传是唯一带 max_upload_bytes 缓冲的写入端点，
    // 放它绕过准入就等于给每个未认证请求预留 32MiB。
    let _admission = match forward.as_ref() {
        Some(forward) => {
            let caller = Caller {
                headers: &headers,
                subject: request_viewer.subject(),
                peer,
            };
            match admit(forward, caller).await {
                Ok(admission) => Some(admission),
                Err(rejected) => return rejection_response(&rejected),
            }
        }
        None => None,
    };
    let limit = runtime.config().max_upload_bytes;
    // 申报大小是唯一能在读字节之前判断的容量事实：缺 Content-Length 的分块慢速
    // 上传可以一直喂到 limit 才被发现，先按 411/413 收口。
    let declared = match declared_length(&headers) {
        Some(declared) if declared <= limit => declared,
        Some(_) => {
            return runtime_error_response(RuntimeError::ResourceLimit {
                resource: "upload_bytes",
                limit,
            })
        }
        None => return (StatusCode::LENGTH_REQUIRED).into_response(),
    };
    as_viewer(&request_viewer, async {
        let Some(forward) = forward else {
            return local_upload(runtime, credentials, declared, request, &request_viewer).await;
        };
        match forward.locate(&credentials.page) {
            Locality::Local => {
                local_upload(runtime, credentials, declared, request, &request_viewer).await
            }
            Locality::Gone => gone_signal(StatusCode::OK),
            Locality::Unsettled => retry_after(StatusCode::SERVICE_UNAVAILABLE),
            Locality::Foreign(node) => {
                let target = Forwarded {
                    node,
                    credentials,
                    declared,
                };
                forwarded_upload(runtime, &forward, target, request, &request_viewer).await
            }
        }
    })
    .await
}

struct Forwarded {
    node: OwnerId,
    credentials: UploadCredentials,
    declared: usize,
}

/// 外来 page 的上传三段式（final_design §3.5）：owner 校验凭据并挂票据，
/// 本机只执行 handler 段（handler 按合同写共享存储），最后回 owner 二次校验。
/// 字节永不过 mesh，mesh 上只走凭据、票据与 UploadedFile 摘要。
async fn forwarded_upload(
    runtime: &LivecellRuntime,
    forward: &Arc<LivecellForward>,
    target: Forwarded,
    request: Request,
    viewer: &Viewer,
) -> axum::response::Response {
    let Forwarded {
        node,
        credentials,
        declared,
    } = target;
    let auth = match serde_json::to_vec(&LcUploadAuth {
        credentials: LcUploadCredentials::from(&credentials),
        size: declared,
    }) {
        Ok(payload) => payload,
        Err(_) => return retry_after(StatusCode::SERVICE_UNAVAILABLE),
    };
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
        Ok((LcReply::Missing, _)) => return runtime_error_response(RuntimeError::PageNotFound),
        // owner 的 4xx 是对这次上传的终局结论：洗成 503 会让浏览器无限重试
        // 一个永远不会成功的请求。
        Ok((LcReply::Inline { http_status, .. }, body)) => return owner_verdict(http_status, body),
        Ok(_) => return retry_after(StatusCode::SERVICE_UNAVAILABLE),
        Err(failure) => return failure_response(forward, LcOp::UploadAuth, &failure),
    };
    let bytes = match read_body(request, declared).await {
        Ok(bytes) => bytes,
        Err(response) => return *response,
    };
    let uploaded = match runtime.upload_via_handler(credentials, bytes, viewer).await {
        Ok(uploaded) => uploaded,
        Err(error) => return runtime_error_response(error),
    };
    commit(forward, node, ticket, uploaded, viewer).await
}

async fn commit(
    forward: &Arc<LivecellForward>,
    node: OwnerId,
    ticket: u64,
    uploaded: UploadedFile,
    viewer: &Viewer,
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
    }
    match reply {
        Ok((
            LcReply::Inline {
                http_status: 200, ..
            },
            _,
        )) => (StatusCode::OK, axum::Json(uploaded)).into_response(),
        // 票据已随 TTL 或 page 回收消失，而 handler 已写完字节：raced 语义，
        // 不诱导重试上传。
        Ok((LcReply::Missing, _)) => runtime_error_response(RuntimeError::UploadRaced),
        // owner 判定 revision 冲突或凭据失效时给的是 409/403：吞掉它会把一次
        // 失败的提交报成 200，浏览器据此认为文件已入库。
        Ok((LcReply::Inline { http_status, .. }, body)) => owner_verdict(http_status, body),
        Ok(_) => retry_after(StatusCode::SERVICE_UNAVAILABLE),
        Err(failure) => failure_response(forward, LcOp::UploadCommit, &failure),
    }
}

fn owner_verdict(http_status: u16, body: bytes::Bytes) -> axum::response::Response {
    if body.is_empty() {
        let error = serde_json::json!({ "error": "Livecell upload rejected by the page owner" });
        let body = serde_json::to_vec(&error).expect("Livecell upload verdict JSON");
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

/// 本机 page 的三段式与转发路径同形：先按申报大小校验凭据挂票据，再读字节，
/// 最后凭票据二次校验。凭据不匹配的请求因此不会先把 body 留在内存里。
async fn local_upload(
    runtime: &LivecellRuntime,
    credentials: UploadCredentials,
    declared: usize,
    request: Request,
    request_viewer: &Viewer,
) -> axum::response::Response {
    let ticket = match runtime
        .upload_authorize(&credentials, request_viewer, declared)
        .await
    {
        Ok(ticket) => ticket,
        Err(error) => return runtime_error_response(error),
    };
    let bytes = match read_body(request, declared).await {
        Ok(bytes) => bytes,
        Err(response) => return *response,
    };
    let uploaded = match runtime
        .upload_via_handler(credentials, bytes, request_viewer)
        .await
    {
        Ok(uploaded) => uploaded,
        Err(error) => return runtime_error_response(error),
    };
    match runtime
        .upload_commit(ticket, &uploaded, request_viewer)
        .await
    {
        Ok(()) => (StatusCode::OK, axum::Json(uploaded)).into_response(),
        Err(error) => runtime_error_response(error),
    }
}

/// 读 body 的上限是申报值而不是 max_upload_bytes，并且读完必须与申报一致：
/// 申报小、实传大的请求会绕过上面按申报做出的全部容量与凭据判断。
async fn read_body(
    request: Request,
    declared: usize,
) -> Result<Vec<u8>, Box<axum::response::Response>> {
    let bytes = axum::body::to_bytes(request.into_body(), declared)
        .await
        .map_err(|_| {
            Box::new(runtime_error_response(RuntimeError::ResourceLimit {
                resource: "upload_bytes",
                limit: declared,
            }))
        })?;
    if bytes.len() != declared {
        return Err(Box::new(runtime_error_response(
            RuntimeError::InvalidUpload,
        )));
    }
    Ok(Vec::from(bytes))
}

fn declared_length(headers: &axum::http::HeaderMap) -> Option<usize> {
    headers
        .get(CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.trim().parse::<usize>().ok())
}

fn gone_signal(status: StatusCode) -> axum::response::Response {
    (
        status,
        [("content-type", "application/json; charset=utf-8")],
        super::super::forward::upload_gone_body(),
    )
        .into_response()
}

fn upload_credentials(headers: &axum::http::HeaderMap) -> Result<UploadCredentials, ()> {
    let text = |name: &'static str| {
        headers
            .get(name)
            .and_then(|value| value.to_str().ok())
            .filter(|value| !value.is_empty())
            .ok_or(())
    };
    Ok(UploadCredentials {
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

/// header 里的百分号编码必须严格：`percent_decode_str` 会把 `%zz` 与孤立的 `%`
/// 原样保留，先按 RFC 3986 校验转义形状，畸形输入仍旧整条拒绝。
fn percent_decode(value: &str) -> Result<String, ()> {
    if !escapes_are_well_formed(value.as_bytes()) {
        return Err(());
    }
    percent_encoding::percent_decode_str(value)
        .decode_utf8()
        .map(|decoded| decoded.into_owned())
        .map_err(|_| ())
}

fn escapes_are_well_formed(bytes: &[u8]) -> bool {
    let mut index = 0;
    while let Some(offset) = bytes[index..].iter().position(|byte| *byte == b'%') {
        let start = index + offset;
        match bytes.get(start + 1..start + 3) {
            Some(pair) if pair.iter().all(u8::is_ascii_hexdigit) => index = start + 3,
            _ => return false,
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::percent_decode;

    #[test]
    fn malformed_percent_escapes_are_rejected_before_decoding() {
        assert_eq!(
            percent_decode("field%3Aavatar"),
            Ok("field:avatar".to_string())
        );
        assert_eq!(percent_decode("%E4%B8%ad"), Ok("中".to_string()));
        // 上传 header 不可信：截断的转义、非十六进制字符与解不出 UTF-8 的字节
        // 都整条拒绝，绝不退化成原样透传。
        for malformed in ["%", "a%", "%2", "%zz", "%2z", "%+f", "%FF"] {
            assert_eq!(percent_decode(malformed), Err(()), "{malformed}");
        }
    }
}
