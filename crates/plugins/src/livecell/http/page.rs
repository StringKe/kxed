use super::super::forward::{LcOp, LcRender, LcReply, LivecellForward};
use super::super::placement::Locality;
use super::super::socket::ForwardSlot;
use super::super::{ctx_viewer, page_guard, session_cookie};
use super::admit::admit_command;
use super::{
    failure_response, peer_addr, proxied_client, rejection_response, retry_after, Caller, LocalGate,
};
use crate::livecell::error_response::{Exits, FirstScreen};
use crate::livecell::mesh::OwnerId;
use axum::extract::OriginalUri;
use axum::http::header::CONTENT_SECURITY_POLICY;
use axum::http::{Extensions, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use kxed_core::AppCtx;
use kxed_livecell::{Layout, LivecellRuntime, MountError, Viewer};
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

/// 首屏渲染的入口事实：限流 key 要用 Security 还原的客户端地址与连接对端，它们只在 extensions 里。
pub(super) struct Ingress {
    headers: HeaderMap,
    client: Option<IpAddr>,
    peer: Option<SocketAddr>,
    local_gate: Option<Arc<LocalGate>>,
    exits: Exits,
    theme: Option<Arc<crate::livecell::assets::ThemeScript>>,
    /// 可缓存页的 `max-age`；普通页面为 `None`。
    cache: Option<Duration>,
}

/// 一条页面路由：`cache` 是可缓存页的 `max-age`，普通页面为 `None`。
pub(super) struct PageRoute {
    pub(super) path: String,
    pub(super) cache: Option<Duration>,
}

pub(super) fn page_route(
    router: Router,
    endpoint: &str,
    page: PageRoute,
    runtime: Arc<LivecellRuntime>,
    layout: Layout,
    slot: Arc<ForwardSlot>,
    local_gate: Arc<LocalGate>,
) -> Router {
    let PageRoute { path, cache } = page;
    let route = path.clone();
    let endpoint = endpoint.to_string();
    let router = router.route(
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
                    let viewer = match ctx_viewer(&ctx, guard.as_deref()) {
                        Ok(viewer) => viewer,
                        Err(error) => return error.into_response(),
                    };
                    let ingress = Ingress {
                        client: proxied_client(&extensions),
                        peer: peer_addr(&extensions),
                        headers,
                        local_gate,
                        exits: exits(&ctx, &viewer, uri.path(), uri.query()),
                        theme: ctx
                            .app_state()
                            .get::<crate::livecell::assets::ThemeScript>(),
                        cache,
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
    );
    super::slash::canonical(router, &path)
}

/// 结果页的出口：装了 Fly 账户路由时首页是 Panel 落点，会话没有当前租户或路径写的是别的租户时另给账户页用于选租户；否则回站点根。
/// 指向本页的首页链接不给。未登录的访客另得到本页所属 guard 的登录页（带本页地址），这个 guard 没有登录页时不给。
fn exits(ctx: &AppCtx, viewer: &Viewer, path: &str, query: Option<&str>) -> Exits {
    let sign_in = (!viewer.is_authenticated())
        .then(|| sign_in_url(ctx, path, query))
        .flatten();
    #[cfg(feature = "livecell-fly")]
    if let Some(accounts) = ctx.app_state().get::<crate::livecell::FlyAccounts>() {
        let home = accounts.home(viewer.tenant());
        return Exits {
            home: (home != path).then_some(home),
            account: (viewer.is_authenticated()
                && (viewer.tenant().is_none() || accounts.is_other_tenant_path(path, viewer)))
            .then(|| accounts.path("profile")),
            sign_in,
            brand: accounts.account_brand().cloned(),
        };
    }
    Exits {
        home: (path != "/").then(|| "/".to_string()),
        account: None,
        sign_in,
        brand: None,
    }
}

/// Livecell 页面的 CSP：fallback 不在 plugin 路由图上，层套不到它，结果页的内联样式要靠 handler 自己带上这条策略。
#[derive(Clone)]
pub(crate) struct PageCsp(pub(crate) String);

/// 站点里没有任何路由接住的地址：登记为应用的 `fallback`，浏览器得到与首屏失败一致的「页面不存在」页面，脚本与探针仍得到 JSON 404。Panel 下的未知地址由 Fly 在面板内渲染，不经过这里。
pub async fn not_found_page(
    ctx: AppCtx,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
) -> Response {
    let Some(runtime) = ctx.app_state().get::<LivecellRuntime>() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let guard = page_guard(&ctx.app_state(), uri.path()).ok().flatten();
    let Ok(viewer) = ctx_viewer(&ctx, guard.as_deref()) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let exits = exits(&ctx, &viewer, uri.path(), uri.query());
    let theme = ctx
        .app_state()
        .get::<crate::livecell::assets::ThemeScript>();
    let mut response = FirstScreen {
        runtime: runtime.as_ref(),
        headers: &headers,
        viewer: &viewer,
        exits: &exits,
        theme: theme.as_ref().and_then(|theme| theme.0.as_ref()),
    }
    .mount_failure(MountError::NotFound);
    let policy = ctx.app_state().get::<PageCsp>();
    if let Some(policy) = policy.and_then(|policy| HeaderValue::from_str(&policy.0).ok()) {
        response
            .headers_mut()
            .entry(CONTENT_SECURITY_POLICY)
            .or_insert(policy);
    }
    response
}

/// 与认证层的 302 同一个落点：本页的 primary guard 登记的登录页，Fly 登记的是账户所属 guard 的 `{base}/login`。
#[cfg(any(feature = "livecell-auth", all(feature = "livecell", feature = "auth")))]
fn sign_in_url(ctx: &AppCtx, path: &str, query: Option<&str>) -> Option<String> {
    let guards = ctx.app_state().get::<crate::auth::AuthGuards>()?;
    let login = guards.login_page(guards.guard_for_path(path)?)?;
    let target = match query {
        Some(query) if !query.is_empty() => format!("{path}?{query}"),
        _ => path.to_string(),
    };
    Some(crate::auth::login_url(login, &target))
}

#[cfg(not(any(feature = "livecell-auth", all(feature = "livecell", feature = "auth"))))]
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
        theme: ingress.theme.as_ref().and_then(|theme| theme.0.as_ref()),
    };
    // 首屏在 mount 之前准入：cookie 由客户端决定，缺省或伪造成 Gone/Unsettled 都落到本机建 page；可缓存页未命中缓存时同样要限流。
    let caller = Caller {
        client: ingress.client,
        viewer,
        peer: ingress.peer,
    };
    let local_gate = ingress.local_gate.as_deref();
    let _admission = match admit_command(forward.as_ref(), local_gate, caller).await {
        Ok(admission) => admission,
        Err(rejected) => return rejection_response(&rejected),
    };
    // 可缓存首屏与 session 无关：不读 cookie，不转发给 owner，本机渲染。
    if let Some(max_age) = ingress.cache {
        let rendered = super::cacheable::render(&layout, path, query, &screen, max_age).await;
        if let Some(response) = rendered {
            return response;
        }
    }
    let Some(forward) = forward else {
        return local_render(layout, path, query, &screen).await;
    };
    let cookie = session_cookie::requested_session(headers);
    match forward.locate(cookie.unwrap_or_default()) {
        Locality::Local | Locality::Gone | Locality::Unsettled => {
            // Gone/Unsettled 的不可达 session 在本机查不到，session_cookie::mount 的 SessionUnavailable 回落会创建新 session 并覆盖 cookie。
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
    let locale = crate::livecell::locale::negotiate(screen.runtime, screen.headers);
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
            // owner 上的 session 已消失或 owner 在 drain：回落到本机全新 mount，保证首屏不返回 5xx。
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
        // 组件未声明 title 时沿用请求路径作为默认 `<title>`。
        Ok(mounted) => {
            // 浏览器拿不到 page token，失败分支不回收就只能等过期，期间占着 max_pages。
            let failure = match layout
                .document(mounted.chrome.title_or(path), &mounted)
                .to_html()
            {
                Ok(html) => match runtime.check_document_html(&html) {
                    Ok(()) => {
                        return session_cookie::status_page_response(
                            mounted.chrome.status_or_ok(),
                            html,
                            Some(&mounted.session),
                        )
                    }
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
