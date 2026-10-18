use super::super::forward::{LcOp, LcRender, LcReply, LivecellForward};
use super::super::placement::Locality;
use super::super::socket::ForwardSlot;
use super::super::{guard_viewer, page_guard, session_cookie};
use super::{
    admit, failure_response, peer_addr, proxied_client, rejection_response, retry_after, Caller,
    LocalGate,
};
use crate::error_response::{Exits, FirstScreen};
use crate::mesh::OwnerId;
use axum::extract::OriginalUri;
use axum::http::{Extensions, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use kxed_core::AppCtx;
use kxed_livecell::{Layout, LivecellRuntime, Viewer};
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

/// 首屏渲染的入口事实：限流 key 要用 Security 还原的客户端地址与连接对端，它们只在 extensions 里。
pub(super) struct Ingress {
    headers: HeaderMap,
    client: Option<IpAddr>,
    peer: Option<SocketAddr>,
    local_gate: Option<Arc<LocalGate>>,
    exits: Exits,
}

pub(super) fn page_route(
    router: Router,
    endpoint: &str,
    path: String,
    runtime: Arc<LivecellRuntime>,
    layout: Layout,
    slot: Arc<ForwardSlot>,
    local_gate: Arc<LocalGate>,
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
                let layout = layout.clone().with_endpoint(endpoint.clone());
                let forward = slot.get();
                let local_gate = forward.is_none().then(|| local_gate.clone());
                async move {
                    let guard = match page_guard(&ctx.app_state(), uri.path()) {
                        Ok(guard) => guard,
                        Err(status) => return status.into_response(),
                    };
                    let viewer = match guard_viewer(ctx.request_context(), guard.as_deref()) {
                        Ok(viewer) => viewer,
                        Err(error) => return error.into_response(),
                    };
                    let ingress = Ingress {
                        client: proxied_client(&extensions),
                        peer: peer_addr(&extensions),
                        headers,
                        local_gate,
                        exits: exits(&ctx, &viewer, uri.path(), uri.query()),
                    };
                    render_page(
                        runtime,
                        layout,
                        forward,
                        uri.path(),
                        uri.query(),
                        &viewer,
                        ingress,
                    )
                    .await
                }
            },
        ),
    )
}

/// 结果页的出口：装了 Fly 账户路由时首页是 Panel 落点，路径写的是别的租户时另给账户页用于换租户；否则回站点根。
/// 指向本页的首页链接不给。未登录的访客另得到本页所属 guard 的登录页（带本页地址），这个 guard 没有登录页时不给。
fn exits(ctx: &AppCtx, viewer: &Viewer, path: &str, query: Option<&str>) -> Exits {
    let sign_in = (!viewer.is_authenticated())
        .then(|| sign_in_url(ctx, path, query))
        .flatten();
    #[cfg(feature = "fly")]
    if let Some(accounts) = ctx.app_state().get::<crate::FlyAccounts>() {
        let home = accounts.home(viewer.tenant());
        return Exits {
            home: (home != path).then_some(home),
            account: (viewer.is_authenticated() && accounts.is_other_tenant_path(path, viewer))
                .then(|| accounts.path("profile")),
            sign_in,
        };
    }
    Exits {
        home: (path != "/").then(|| "/".to_string()),
        account: None,
        sign_in,
    }
}

/// 与认证层的 302 同一个落点：本页的 primary guard 登记的登录页，Fly 登记的是账户所属 guard 的 `{base}/login`。
#[cfg(feature = "auth")]
fn sign_in_url(ctx: &AppCtx, path: &str, query: Option<&str>) -> Option<String> {
    let guards = ctx.app_state().get::<kxed_plugin_auth::AuthGuards>()?;
    let login = guards.login_page(guards.guard_for_path(path)?)?;
    let target = match query {
        Some(query) if !query.is_empty() => format!("{path}?{query}"),
        _ => path.to_string(),
    };
    Some(kxed_plugin_auth::login_url(login, &target))
}

#[cfg(not(feature = "auth"))]
fn sign_in_url(_ctx: &AppCtx, _path: &str, _query: Option<&str>) -> Option<String> {
    None
}

async fn render_page(
    runtime: Arc<LivecellRuntime>,
    layout: Layout,
    forward: Option<Arc<LivecellForward>>,
    path: &str,
    query: Option<&str>,
    viewer: &Viewer,
    ingress: Ingress,
) -> Response {
    let headers = &ingress.headers;
    let screen = FirstScreen {
        runtime: runtime.as_ref(),
        headers,
        viewer,
        exits: &ingress.exits,
    };
    let Some(forward) = forward else {
        let _admission = match &ingress.local_gate {
            Some(gate) => {
                let caller = Caller {
                    client: ingress.client,
                    viewer,
                    peer: ingress.peer,
                };
                match gate.admit(caller).await {
                    Ok(admission) => Some(admission),
                    Err(rejected) => return rejection_response(&rejected),
                }
            }
            None => None,
        };
        return local_render(layout, path, query, &screen).await;
    };
    // 本机首屏同样在 mount 之前准入：cookie 由客户端决定，缺省或伪造成 Gone/Unsettled 都落到本机建 page。
    let caller = Caller {
        client: ingress.client,
        viewer,
        peer: ingress.peer,
    };
    let _admission = match admit(&forward, caller).await {
        Ok(admission) => admission,
        Err(rejected) => return rejection_response(&rejected),
    };
    let cookie = session_cookie::requested_session(headers);
    match forward.locate(cookie.unwrap_or_default()) {
        Locality::Local | Locality::Gone | Locality::Unsettled => {
            // Gone/Unsettled 的旧 session 在本机必然查不到，session_cookie::mount
            // 的 SessionUnavailable 回落会给出全新 session 并覆盖 cookie。
            local_render(layout, path, query, &screen).await
        }
        Locality::Foreign(node) => {
            let target = RenderTarget {
                path,
                query,
                cookie,
                screen: &screen,
            };
            forwarded_render(layout, forward, node, target).await
        }
    }
}

struct RenderTarget<'a> {
    path: &'a str,
    query: Option<&'a str>,
    cookie: Option<&'a str>,
    screen: &'a FirstScreen<'a>,
}

async fn forwarded_render(
    layout: Layout,
    forward: Arc<LivecellForward>,
    node: OwnerId,
    target: RenderTarget<'_>,
) -> Response {
    let screen = target.screen;
    let locale = crate::locale::negotiate(screen.runtime, screen.headers);
    let payload = match serde_json::to_vec(&LcRender {
        path: target.path.to_string(),
        query: target.query.map(str::to_string),
        session: target.cookie.map(str::to_string),
        locale: Some(locale.to_string()),
    }) {
        Ok(payload) => payload,
        Err(_) => return retry_after(StatusCode::SERVICE_UNAVAILABLE),
    };
    let request_viewer = screen.viewer;
    let reply = forward
        .ask_owner(node, LcOp::Render, request_viewer, payload.into())
        .await;
    if let Ok((reply, _)) = &reply {
        forward.record_reply(LcOp::Render, reply);
    }
    match reply {
        Ok((
            LcReply::Inline {
                http_status,
                session,
            },
            body,
        )) => {
            if http_status == 200 {
                session_cookie::page_response(body, session.as_deref())
            } else {
                // owner 侧 mount 失败（路径不存在等）保持 owner 给出的 HTTP 状态。
                screen.forwarded_failure(http_status, body, session.as_deref())
            }
        }
        Ok((reply @ LcReply::Stream { .. }, _)) => {
            match forward.fetch_stream(node, &reply, request_viewer).await {
                Ok((http_status, session, body)) => {
                    forward.record_ok(LcOp::Render);
                    if http_status == 200 {
                        session_cookie::page_response(body, session.as_deref())
                    } else {
                        screen.forwarded_failure(http_status, body, session.as_deref())
                    }
                }
                Err(failure) => failure_response(&forward, LcOp::Render, &failure),
            }
        }
        Ok((LcReply::Missing, _)) | Ok((LcReply::Draining, _)) => {
            // owner 上的 session 已消失或 owner 在 drain：本机全新 mount 兜底，
            // 这正是首屏永不 5xx 的关键回落。
            local_render(layout, target.path, target.query, screen).await
        }
        Ok((LcReply::Busy, _)) => retry_after(StatusCode::SERVICE_UNAVAILABLE),
        Err(failure) if failure.owner_stopped() => {
            forward.record_failure(LcOp::Render, &failure);
            local_render(layout, target.path, target.query, screen).await
        }
        Err(failure) => failure_response(&forward, LcOp::Render, &failure),
    }
}

async fn local_render(
    layout: Layout,
    path: &str,
    query: Option<&str>,
    screen: &FirstScreen<'_>,
) -> Response {
    let runtime = screen.runtime;
    let mounted =
        session_cookie::mount(runtime, path, query, screen.viewer.clone(), screen.headers).await;
    match mounted {
        // 组件没声明 title 时沿用请求路径：既有页面的 <title> 因此不变。
        Ok(mounted) => {
            // 浏览器拿不到 page token，失败分支不回收就只能等过期，期间占着 max_pages。
            let failure = match layout
                .document(mounted.chrome.title_or(path), &mounted)
                .to_html()
            {
                Ok(html) => match runtime.check_document_html(&html) {
                    Ok(()) => return session_cookie::page_response(html, Some(&mounted.session)),
                    Err(error) => screen.runtime_failure(error),
                },
                Err(error) => screen.document_failure(&error),
            };
            let _ = runtime.drop_page(&mounted.page).await;
            failure
        }
        Err(error) => screen.mount_failure(error),
    }
}
