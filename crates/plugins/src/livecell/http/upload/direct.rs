//! 直传的两个端点：授权与回报都先核对同源 CSRF 并由 page 的 owner 校验凭据与页面访问策略；
//! 授权在本机签 PUT URL，回报核对授权 token 与暂存对象并转存。字节不经过本进程。

use super::cleanup::{Ticket, UploadCleanup};
use super::headers::upload_credentials;
use super::{UploadTasks, decode_ticket, owner_verdict, upload_gone_response};
use crate::livecell::forward::{LcOp, LcReply, LcUploadAuth, LcUploadCredentials, LivecellForward};
use crate::livecell::http::{
    Caller, admit, failure_response, peer_addr, proxied_client, rejection_response, retry_after,
};
use crate::livecell::object_upload::direct::DirectRequest;
use crate::livecell::placement::Locality;
use crate::livecell::{ObjectStoreUploads, as_viewer, runtime_error_response};
use kxed_core::http::extract::Request;
use kxed_core::http::response::{IntoResponse, Response};
use kxed_core::http::{HeaderMap, StatusCode};
use kxed_core::{AllowedOrigins, AppCtx, RequestScheme, TrustedForwardedHost};
use kxed_livecell::{LivecellRuntime, RuntimeError, UploadCredentials, Viewer};
use std::sync::Arc;

/// 准入、viewer、存储句柄与申报信息：两个端点共用的前置。
struct Prelude {
    credentials: UploadCredentials,
    viewer: Viewer,
    uploads: Arc<ObjectStoreUploads>,
    size: Option<u64>,
    token: Option<String>,
    _admission: Option<crate::livecell::forward::Admission>,
}

/// 只取请求头与来源地址：body 不读，`Request` 本身不跨 await 持有。
async fn prelude(
    forward: Option<&Arc<LivecellForward>>,
    ctx: &AppCtx,
    request: Request,
) -> Result<Prelude, Box<Response>> {
    let client = proxied_client(request.extensions());
    let peer = peer_addr(request.extensions());
    let headers = request.headers();
    let allowed = ctx.app_state().get::<AllowedOrigins>();
    let allowed_slice = allowed.as_deref().map_or(&[][..], AllowedOrigins::as_slice);
    let scheme = RequestScheme::from_extensions(request.extensions());
    let trusted_host = TrustedForwardedHost::from_extensions(request.extensions());
    if !kxed_core::accepts_with_trusted_host(
        headers,
        request.uri(),
        allowed_slice,
        Some(scheme),
        trusted_host,
    ) {
        return Err(Box::new(runtime_error_response(RuntimeError::Forbidden)));
    }
    let credentials = upload_credentials(headers)
        .map_err(|()| runtime_error_response(RuntimeError::InvalidUpload))?;
    let guard = headers
        .get("x-kxed-guard")
        .and_then(|value| value.to_str().ok());
    let viewer = crate::livecell::viewer_grants::ctx_viewer_async(ctx, guard)
        .await
        .map_err(IntoResponse::into_response)?;
    let Ok(uploads) = ctx.require_state::<ObjectStoreUploads>() else {
        return Err(Box::new(runtime_error_response(
            RuntimeError::UploadUnavailable,
        )));
    };
    let size = declared_size(headers);
    let token = headers
        .get("x-kxed-upload-token")
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    drop(request);
    let admission = match forward {
        Some(forward) => {
            let caller = Caller {
                client,
                viewer: &viewer,
                peer,
            };
            Some(
                admit(forward, caller)
                    .await
                    .map_err(|rejected| rejection_response(&rejected))?,
            )
        }
        None => None,
    };
    Ok(Prelude {
        credentials,
        viewer,
        uploads,
        size,
        token,
        _admission: admission,
    })
}

pub(crate) async fn grant(
    runtime: &LivecellRuntime,
    forward: Option<Arc<LivecellForward>>,
    tasks: &UploadTasks,
    ctx: AppCtx,
    request: Request,
) -> Response {
    let prelude = match prelude(forward.as_ref(), &ctx, request).await {
        Ok(prelude) => prelude,
        Err(response) => return *response,
    };
    let limit = prelude.uploads.direct_max_bytes();
    let size = match prelude.size {
        Some(size) if size > 0 && size <= limit => size,
        Some(_) => {
            return runtime_error_response(RuntimeError::ResourceLimit {
                resource: "upload_bytes",
                limit: usize::try_from(limit).unwrap_or(usize::MAX),
            });
        }
        None => return runtime_error_response(RuntimeError::InvalidUpload),
    };
    let viewer = prelude.viewer.clone();
    as_viewer(runtime, &viewer, async {
        if let Err(response) = authorized(runtime, forward.as_ref(), tasks, &prelude).await {
            return *response;
        }
        let credentials = &prelude.credentials;
        let direct = DirectRequest {
            page: &credentials.page,
            field: &credentials.field,
            name: &credentials.name,
            size,
            viewer: &prelude.viewer,
        };
        match prelude.uploads.grant(&direct).await {
            Ok(grant) => (StatusCode::OK, kxed_core::http::extract::Json(grant)).into_response(),
            Err(error) => runtime_error_response(RuntimeError::Upload(error)),
        }
    })
    .await
}

pub(crate) async fn complete(
    runtime: &LivecellRuntime,
    forward: Option<Arc<LivecellForward>>,
    tasks: &UploadTasks,
    ctx: AppCtx,
    request: Request,
) -> Response {
    let prelude = match prelude(forward.as_ref(), &ctx, request).await {
        Ok(prelude) => prelude,
        Err(response) => return *response,
    };
    let credentials = &prelude.credentials;
    let (Some(token), true) = (prelude.token.as_deref(), valid_name(&credentials.name)) else {
        return runtime_error_response(RuntimeError::InvalidUpload);
    };
    let viewer = prelude.viewer.clone();
    as_viewer(runtime, &viewer, async {
        if let Err(response) = authorized(runtime, forward.as_ref(), tasks, &prelude).await {
            return *response;
        }
        match prelude
            .uploads
            .complete(
                token,
                &credentials.page,
                &credentials.field,
                &credentials.name,
                &prelude.viewer,
            )
            .await
        {
            Ok(file) => (StatusCode::OK, kxed_core::http::extract::Json(file)).into_response(),
            Err(error) => runtime_error_response(RuntimeError::Upload(error)),
        }
    })
    .await
}

/// 与中转上传的授权段同一校验：page、连接、CSRF、revision 与 viewer，另要求字段声明了 `direct()`。
/// 票据只用来复用这段校验，拿到即归还。
async fn authorized(
    runtime: &LivecellRuntime,
    forward: Option<&Arc<LivecellForward>>,
    tasks: &UploadTasks,
    prelude: &Prelude,
) -> Result<(), Box<Response>> {
    let credentials = &prelude.credentials;
    let node = match forward.map(|forward| forward.locate(&credentials.page)) {
        None | Some(Locality::Local) => {
            let ticket = runtime
                .upload_authorize_direct(credentials, &prelude.viewer, None)
                .await
                .map_err(|error| match error {
                    RuntimeError::PageNotFound => upload_gone_response(runtime, credentials),
                    other => runtime_error_response(other),
                })?;
            runtime.upload_release(ticket);
            return Ok(());
        }
        Some(Locality::Gone) => return Err(Box::new(upload_gone_response(runtime, credentials))),
        Some(Locality::Unsettled) => {
            return Err(Box::new(retry_after(StatusCode::SERVICE_UNAVAILABLE)));
        }
        Some(Locality::Foreign(node)) => node,
    };
    let forward = forward.expect("a foreign page implies an active forward");
    let nonce = runtime
        .upload_nonce()
        .map_err(|_| retry_after(StatusCode::SERVICE_UNAVAILABLE))?;
    let auth = serde_json::to_vec(&LcUploadAuth {
        credentials: LcUploadCredentials::from(credentials),
        size: 0,
        nonce: nonce.clone(),
        direct: true,
        import: false,
    })
    .map_err(|_| retry_after(StatusCode::SERVICE_UNAVAILABLE))?;
    // owner 签下的票据由 cleanup 在返回时按 nonce 归还，回复丢失时同样如此。
    let mut cleanup = UploadCleanup::new(
        runtime,
        tasks,
        &prelude.viewer,
        Ticket::Remote {
            forward: forward.clone(),
            node,
            nonce,
        },
    );
    let reply = forward
        .ask_owner(node, LcOp::UploadAuth, &prelude.viewer, auth.into())
        .await;
    if let Ok((reply, _)) = &reply {
        forward.record_reply(LcOp::UploadAuth, reply);
    }
    let verdict = match reply {
        Ok((
            LcReply::Inline {
                http_status: 200, ..
            },
            body,
        )) if decode_ticket(&body).is_some() => Ok(()),
        Ok((LcReply::Missing, _)) => {
            cleanup.ticket_consumed();
            Err(upload_gone_response(runtime, credentials))
        }
        Ok((LcReply::Inline { http_status, .. }, body)) if http_status != 200 => {
            cleanup.ticket_consumed();
            Err(owner_verdict(http_status, body))
        }
        Ok(_) => Err(retry_after(StatusCode::SERVICE_UNAVAILABLE)),
        Err(failure) => Err(failure_response(forward, LcOp::UploadAuth, &failure)),
    };
    verdict.map_err(Box::new)
}

fn declared_size(headers: &HeaderMap) -> Option<u64> {
    headers
        .get("x-kxed-upload-size")?
        .to_str()
        .ok()?
        .trim()
        .parse()
        .ok()
}

/// 与中转上传描述符的名字规则一致：非空、不超过 1024 字节、不含控制字符。
fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 1024 && !name.bytes().any(|byte| byte.is_ascii_control())
}
