use super::super::forward::{LcOp, LcRender, LcReply, LivecellForward};
use super::super::placement::Locality;
use super::super::socket::ForwardSlot;
use super::super::{ctx_viewer, page_guard, session_cookie};
use super::admit::admit_command;
use super::cache;
use super::exits::exits;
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
    extra_head: Option<Arc<LayoutExtraHead>>,
    /// 可缓存页的 `max-age`；普通页面为 `None`。
    cache: Option<Duration>,
    #[cfg(feature = "cache")]
    pub(super) page_cache: Option<Arc<crate::cache::Cache>>,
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
                    let viewer = match crate::livecell::viewer_grants::ctx_enriched_viewer(&ctx, guard.as_deref()).await {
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
                        extra_head: ctx.app_state().get::<LayoutExtraHead>(),
                        cache,
                        #[cfg(feature = "cache")]
                        page_cache: ctx.app_state().get::<crate::cache::Cache>(),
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

/// Livecell 页面的 CSP：fallback 不在 plugin 路由图上，层套不到它，结果页的内联样式要靠 handler 自己带上这条策略。
#[derive(Clone)]
pub(crate) struct PageCsp(pub(crate) String);

/// `Layout::with_head` 注入的应用级 head 元素（favicon/meta/manifest 等），供 `FirstScreen` 与独立结果页继承。
#[derive(Clone, Default)]
pub(crate) struct LayoutExtraHead(pub(crate) Vec<kxed_livecell::HeadTag>);

fn retry_href_for(path: &str, query: Option<&str>) -> String {
    match query {
        Some(q) if !q.is_empty() => format!("{path}?{q}"),
        _ => path.to_owned(),
    }
}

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
    let extra_head = ctx.app_state().get::<LayoutExtraHead>();
    let retry_href = retry_href_for(uri.path(), uri.query());
    let mut response = FirstScreen {
        runtime: runtime.as_ref(),
        headers: &headers,
        viewer: &viewer,
        exits: &exits,
        theme: theme.as_ref().and_then(|theme| theme.0.as_ref()),
        extra_head: extra_head.as_deref().map_or(&[], |tags| tags.0.as_slice()),
        retry_href: &retry_href,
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
    let retry_href = retry_href_for(path, query);
    let screen = FirstScreen {
        runtime: runtime.as_ref(),
        headers,
        viewer,
        exits: &ingress.exits,
        theme: ingress.theme.as_ref().and_then(|theme| theme.0.as_ref()),
        extra_head: ingress
            .extra_head
            .as_deref()
            .map_or(&[], |tags| tags.0.as_slice()),
        retry_href: &retry_href,
    };
    // 可缓存匿名首屏先查服务端 HTML 缓存：命中时直接返回，不占准入槽位也不挂载组件。
    if let Some(max_age) = ingress.cache {
        if let Some(hit) = cache::try_hit(&ingress, path, query, &screen, max_age).await {
            return hit;
        }
    }
    // 首屏在 mount 之前准入：cookie 由客户端决定，缺省或伪造成 Gone/Unsettled 都落到本机建 page；可缓存页未命中缓存时同样要限流。
    let caller = Caller {
        client: ingress.client,
        viewer,
        peer: ingress.peer,
    };
    let local_gate = ingress.local_gate.as_deref();
    let _admission = match admit_command(forward.as_ref(), local_gate, caller).await {
        Ok(admission) => admission,
        Err(rejected) => {
            let fallback = rejection_response(&rejected);
            return screen.status_failure(fallback.status(), fallback);
        }
    };
    // 可缓存首屏与 session 无关：不读 cookie，不转发给 owner，本机渲染并在匿名无态时写入服务端缓存。
    if let Some(max_age) = ingress.cache {
        if let Some(response) =
            cache::render_and_store(&ingress, &layout, path, query, &screen, max_age).await
        {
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
        Ok((LcReply::Busy, _)) => {
            let fallback = retry_after(StatusCode::SERVICE_UNAVAILABLE);
            screen.status_failure(fallback.status(), fallback)
        }
        Err(failure) if failure.owner_stopped() => {
            forward.record_failure(LcOp::Render, &failure);
            local_render(layout, target.path, target.query, screen).await
        }
        Err(failure) => {
            let fallback = failure_response(&forward, LcOp::Render, &failure);
            screen.status_failure(fallback.status(), fallback)
        }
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
