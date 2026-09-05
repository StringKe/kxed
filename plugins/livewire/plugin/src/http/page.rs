use super::super::forward::{LivewireForward, LwOp, LwRender, LwReply};
use super::super::placement::Locality;
use super::super::{session_cookie, viewer};
use super::{
    admit, failure_response, peer_addr, rejection_response, retry_after, status_with_cookie, Caller,
};
use crate::mesh::OwnerId;
use axum::extract::OriginalUri;
use axum::http::header::CONTENT_TYPE;
use axum::http::{Extensions, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use kxed_core::{AppCtx, Identity};
use kxed_livewire::{Layout, LivewireRuntime};
use std::net::SocketAddr;
use std::sync::Arc;

/// 首屏渲染的入口事实：限流 key 要用连接对端地址，它只在 extensions 里。
pub(super) struct Ingress {
    headers: HeaderMap,
    peer: Option<SocketAddr>,
}

pub(super) fn page_route(
    router: Router,
    endpoint: &str,
    path: String,
    runtime: Arc<LivewireRuntime>,
    layout: Layout,
    forward: Option<Arc<LivewireForward>>,
) -> Router {
    let route = path.clone();
    let endpoint = endpoint.to_string();
    router.route(
        &route,
        get(
            move |ctx: AppCtx,
                  OriginalUri(uri): OriginalUri,
                  extensions: Extensions,
                  headers: HeaderMap| {
                let runtime = runtime.clone();
                let layout = layout.clone().endpoint(endpoint.clone());
                let forward = forward.clone();
                async move {
                    let identity = ctx.identity();
                    let ingress = Ingress {
                        peer: peer_addr(&extensions),
                        headers,
                    };
                    render_page(
                        runtime,
                        layout,
                        forward,
                        uri.path(),
                        uri.query(),
                        identity.as_deref(),
                        ingress,
                    )
                    .await
                }
            },
        ),
    )
}

async fn render_page(
    runtime: Arc<LivewireRuntime>,
    layout: Layout,
    forward: Option<Arc<LivewireForward>>,
    path: &str,
    query: Option<&str>,
    identity: Option<&Identity>,
    ingress: Ingress,
) -> Response {
    let headers = &ingress.headers;
    let Some(forward) = forward else {
        return local_render(runtime, layout, path, query, identity, headers).await;
    };
    let cookie = session_cookie::requested_session(headers);
    match forward.locate(cookie.unwrap_or_default()) {
        Locality::Local | Locality::Gone | Locality::Unsettled => {
            // Gone/Unsettled 的旧 session 在本机必然查不到，session_cookie::mount
            // 的 SessionUnavailable 回落会给出全新 session 并覆盖 cookie。
            local_render(runtime, layout, path, query, identity, headers).await
        }
        Locality::Foreign(node) => {
            let caller = Caller {
                headers,
                subject: identity.map(Identity::subject),
                peer: ingress.peer,
            };
            let _admission = match admit(&forward, caller).await {
                Ok(admission) => admission,
                Err(rejected) => return rejection_response(&rejected),
            };
            let target = RenderTarget {
                path,
                query,
                cookie,
                identity,
                headers,
            };
            forwarded_render(runtime, layout, forward, node, target).await
        }
    }
}

struct RenderTarget<'a> {
    path: &'a str,
    query: Option<&'a str>,
    cookie: Option<&'a str>,
    identity: Option<&'a Identity>,
    headers: &'a HeaderMap,
}

async fn forwarded_render(
    runtime: Arc<LivewireRuntime>,
    layout: Layout,
    forward: Arc<LivewireForward>,
    node: OwnerId,
    target: RenderTarget<'_>,
) -> Response {
    let payload = match serde_json::to_vec(&LwRender {
        path: target.path.to_string(),
        query: target.query.map(str::to_string),
        session: target.cookie.map(str::to_string),
    }) {
        Ok(payload) => payload,
        Err(_) => return retry_after(StatusCode::SERVICE_UNAVAILABLE),
    };
    let request_viewer = viewer(target.identity);
    match forward
        .ask_owner(node, LwOp::Render, &request_viewer, payload.into())
        .await
    {
        Ok((
            LwReply::Inline {
                http_status,
                session,
            },
            body,
        )) => {
            forward.record_ok(LwOp::Render);
            if http_status == 200 {
                html_response(body, session.as_deref())
            } else {
                // owner 侧 mount 失败（路径不存在等）保持 owner 给出的 HTTP 状态。
                status_with_cookie(http_status, body, session.as_deref())
            }
        }
        Ok((reply @ LwReply::Stream { .. }, _)) => {
            match forward.fetch_stream(node, &reply, &request_viewer).await {
                Ok((http_status, session, body)) => {
                    forward.record_ok(LwOp::Render);
                    if http_status == 200 {
                        html_response(body, session.as_deref())
                    } else {
                        status_with_cookie(http_status, body, session.as_deref())
                    }
                }
                Err(failure) => failure_response(&forward, LwOp::Render, &failure),
            }
        }
        Ok((LwReply::Missing, _)) | Ok((LwReply::Draining, _)) => {
            // owner 上的 session 已消失或 owner 在 drain：本机全新 mount 兜底，
            // 这正是首屏永不 5xx 的关键回落。
            local_render(
                runtime,
                layout,
                target.path,
                target.query,
                target.identity,
                target.headers,
            )
            .await
        }
        Ok((LwReply::Busy, _)) => retry_after(StatusCode::SERVICE_UNAVAILABLE),
        Err(failure) => failure_response(&forward, LwOp::Render, &failure),
    }
}

async fn local_render(
    runtime: Arc<LivewireRuntime>,
    layout: Layout,
    path: &str,
    query: Option<&str>,
    identity: Option<&Identity>,
    headers: &HeaderMap,
) -> Response {
    match session_cookie::mount(runtime.as_ref(), path, query, viewer(identity), headers).await {
        // 组件没声明 title 时沿用请求路径：既有页面的 <title> 因此不变。
        Ok(mounted) => match layout
            .document(mounted.chrome.title_or(path), &mounted)
            .to_html()
        {
            Ok(html) => match runtime.check_document_html(&html) {
                Ok(()) => session_cookie::page_response(html, &mounted.session),
                Err(error) => {
                    let _ = runtime.drop_page(&mounted.page).await;
                    super::super::runtime_error_response(error)
                }
            },
            Err(error) => (StatusCode::INTERNAL_SERVER_ERROR, error.to_string()).into_response(),
        },
        Err(error) => super::super::mount_error_response(error),
    }
}

fn html_response(body: bytes::Bytes, session: Option<&str>) -> Response {
    let mut response = (
        StatusCode::OK,
        [(CONTENT_TYPE, "text/html; charset=utf-8")],
        body,
    )
        .into_response();
    if let Some(session) = session {
        session_cookie::apply(&mut response, session);
    }
    response
}
