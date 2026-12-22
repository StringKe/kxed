use super::forward::{LcOp, LcReply, LivecellForward, RemountOutcome};
use super::http::{json_bytes, protocol_error_response};
use super::placement::Locality;
use super::{as_viewer, remount_detached, runtime_error_response, CommandTasks};
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE, COOKIE, SET_COOKIE};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Router;
use kxed_core::AppCtx;
use kxed_livecell::{LivecellRuntime, MountError, MountedPage, RuntimeError, Viewer};
use std::sync::Arc;

const COOKIE_NAME: &str = "kxed_livecell_session";

pub(super) async fn mount(
    runtime: &LivecellRuntime,
    path: &str,
    query: Option<&str>,
    viewer: Viewer,
    headers: &HeaderMap,
) -> Result<MountedPage, MountError> {
    let requested = headers
        .get(COOKIE)
        .and_then(|value| value.to_str().ok())
        .and_then(session_token);
    let locale = crate::livecell::locale::negotiate(runtime, headers);
    let scope = viewer.clone();
    as_viewer(runtime, &scope, async move {
        if let Some(session) = requested {
            let mounted =
                runtime.mount_localized(path, query, viewer.clone(), Some(session), locale.clone());
            match mounted.await {
                Ok(mounted) => return Ok(mounted),
                Err(MountError::SessionUnauthorized | MountError::SessionUnavailable) => {}
                Err(error) => return Err(error),
            }
        }
        runtime
            .mount_localized(path, query, viewer, None, locale)
            .await
    })
    .await
}

/// 首屏 HTML 含登录身份下的业务数据，登出后浏览器历史导航不能从缓存重放它。
pub(super) fn page_response(html: impl IntoResponse, session: Option<&str>) -> Response {
    let headers = [
        (CONTENT_TYPE, "text/html; charset=utf-8"),
        (CACHE_CONTROL, "no-store"),
    ];
    let mut response = (headers, html).into_response();
    if let Some(session) = session {
        apply(&mut response, session);
    }
    response
}

/// 首屏正文照常，状态码取组件声明的（页面不存在是 404）；声明不是合法状态码时保持 200。
pub(super) fn status_page_response(
    status: u16,
    html: impl IntoResponse,
    session: Option<&str>,
) -> Response {
    let mut response = page_response(html, session);
    if let Ok(status) = StatusCode::from_u16(status) {
        *response.status_mut() = status;
    }
    response
}

pub(super) fn requested_session(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(COOKIE)
        .and_then(|value| value.to_str().ok())
        .and_then(session_token)
}

#[derive(Clone)]
struct IssuedSession(String);

/// 响应只记下要下发的 session；cookie 属性由 `finalize` 按配置统一写出。
pub(super) fn apply(response: &mut Response, session: &str) {
    response
        .extensions_mut()
        .insert(IssuedSession(session.to_string()));
}

pub(super) fn finalize(router: Router, secure: bool) -> Router {
    router.layer(axum::middleware::map_response(
        move |mut response: Response| async move {
            if let Some(IssuedSession(session)) =
                response.extensions_mut().remove::<IssuedSession>()
            {
                let secure = if secure { "; Secure" } else { "" };
                let cookie =
                    format!("{COOKIE_NAME}={session}; Path=/; HttpOnly; SameSite=Lax{secure}");
                response.headers_mut().insert(
                    SET_COOKIE,
                    HeaderValue::from_str(&cookie)
                        .expect("opaque Livecell session token is a valid cookie"),
                );
            }
            response
        },
    ))
}

fn session_token(header: &str) -> Option<&str> {
    header
        .split(';')
        .filter_map(|part| part.trim().split_once('='))
        .find_map(|(name, value)| {
            (name == COOKIE_NAME
                && matches!(value.len(), 32 | 48)
                && value.bytes().all(|byte| byte.is_ascii_hexdigit()))
            .then_some(value)
        })
}

/// remount 的路由按 session tag 而不是 page tag：触发重挂的 page tag 已失效，按它路由会形成 404 死循环；确知未送达的转发失败宁可 session 分叉也不让页面失效。
pub(super) async fn remount_command(
    runtime: Arc<LivecellRuntime>,
    commands: &CommandTasks,
    forward: Arc<LivecellForward>,
    ctx: AppCtx,
    body: Vec<u8>,
    (headers, extensions): (&HeaderMap, &axum::http::Extensions),
    request_viewer: &Viewer,
) -> Response {
    let cookie = requested_session(headers);
    let locality = cookie.map(|session| forward.locate(session));
    let locale = crate::livecell::locale::negotiate(&runtime, headers);
    if let Some(Locality::Foreign(node)) = locality {
        if let Ok(payload) = super::http::raw_message_payload(body.clone(), cookie, Some(&locale)) {
            let reply = forward
                .ask_owner(node, LcOp::Message, request_viewer, payload.into())
                .await;
            if let Ok((reply, _)) = &reply {
                forward.record_reply(LcOp::Message, reply);
            }
            match reply {
                Ok((
                    LcReply::Inline {
                        http_status,
                        session,
                    },
                    reply_body,
                )) => {
                    return super::http::status_with_cookie(
                        http_status,
                        reply_body,
                        session.as_deref(),
                    );
                }
                // 大响应必须按块拉回：owner 已完成重挂，放弃会把已成功的重挂报错；拉取失败回可重试的 503，重发由 owner 的重挂回放给出同一结果。
                Ok((reply @ LcReply::Stream { .. }, _)) => {
                    match forward.fetch_stream(node, &reply, request_viewer).await {
                        Ok((http_status, session, reply_body)) => {
                            forward.record_ok(LcOp::Message);
                            return super::http::status_with_cookie(
                                http_status,
                                reply_body,
                                session.as_deref(),
                            );
                        }
                        Err(failure) => {
                            forward.record_failure(LcOp::Message, &failure);
                            return super::http::retry_after(StatusCode::SERVICE_UNAVAILABLE);
                        }
                    }
                }
                // Busy 与 Draining 时 owner 上的 session 仍然活着，本地新建与转发失败同样是分叉。
                Ok((LcReply::Busy | LcReply::Draining, _)) => {
                    forward
                        .metrics()
                        .record_remount(RemountOutcome::SessionForked);
                }
                Ok(_) => {}
                // 结果不明时 owner 可能已完成重挂，回 503 让浏览器以同一 event_id 重发，由 owner 幂等回放。
                Err(failure) if failure.runtime_error() == RuntimeError::OutcomeUnknown => {
                    forward.record_failure(LcOp::Message, &failure);
                    return super::http::retry_after(StatusCode::SERVICE_UNAVAILABLE);
                }
                // 确知未送达时 owner 上的 session 可能仍然活着，本地新建就是分叉。
                Err(failure) => {
                    forward.record_failure(LcOp::Message, &failure);
                    forward
                        .metrics()
                        .record_remount(RemountOutcome::SessionForked);
                }
            }
        }
    }
    let session_for_remount = match locality {
        Some(Locality::Local) => cookie,
        _ => None,
    };
    let retire = cookie.map(|session| (&forward, session));
    let request = RemountRequest {
        body,
        session: session_for_remount,
        headers,
        extensions,
    };
    local_remount(runtime, commands, ctx, request, Some(&forward), retire).await
}

/// 本机重挂的输入：请求头用于重新协商 locale，扩展用于注入当前会话 CSRF 令牌。
struct RemountRequest<'a> {
    body: Vec<u8>,
    session: Option<&'a str>,
    headers: &'a HeaderMap,
    extensions: &'a axum::http::Extensions,
}

/// forward 关闭但 recovery 开启时的重挂入口：没有这条路径，已失效 page 的 Remount POST 会再次被转成 Remount 信号，浏览器原地循环直到 fatal。
pub(super) async fn local_remount_command(
    runtime: Arc<LivecellRuntime>,
    commands: &CommandTasks,
    ctx: AppCtx,
    body: Vec<u8>,
    headers: &HeaderMap,
    extensions: &axum::http::Extensions,
) -> Response {
    // 跨节点切换携带的原 session 在本机不存在：先过滤避免 mount 执行两次再按 SessionUnavailable 回退，并触发 Set-Cookie 刷新会话。
    let session = requested_session(headers).filter(|session| runtime.has_session(session));
    let request = RemountRequest {
        body,
        session,
        headers,
        extensions,
    };
    local_remount(runtime, commands, ctx, request, None, None).await
}

/// `retire` 是作废广播的收件凭据：待替换 page 所在 session 的 cookie，没有它就不广播。
async fn local_remount(
    runtime: Arc<LivecellRuntime>,
    commands: &CommandTasks,
    ctx: AppCtx,
    request: RemountRequest<'_>,
    forward: Option<&Arc<LivecellForward>>,
    retire: Option<(&Arc<LivecellForward>, &str)>,
) -> Response {
    let RemountRequest {
        body,
        session,
        headers,
        extensions,
    } = request;
    let message = match runtime.decode_message(&body) {
        Ok(message) => message,
        Err(error) => return protocol_error_response(error),
    };
    let retired = message.page.clone();
    let request_viewer = match crate::livecell::viewer_grants::ctx_enriched_viewer(
        &ctx,
        message.guard.as_deref(),
        headers,
    )
    .await
    {
        Ok(viewer) => crate::livecell::viewer_grants::attach_session_csrf(viewer, extensions).await,
        Err(error) => return error.into_response(),
    };
    let locale = crate::livecell::locale::negotiate(&runtime, headers);
    let remounted = remount_detached(
        &runtime,
        commands,
        message,
        &request_viewer,
        session,
        locale,
    );
    match remounted.await {
        Ok(remounted) => {
            let body = match runtime.encode_response(&remounted.response) {
                Ok(body) => body,
                Err(error) => return runtime_error_response(error),
            };
            if let Some((forward, session)) = retire {
                super::fanout::broadcast_retire(forward, &retired, session);
            }
            record(forward, RemountOutcome::Ok);
            let mut response = json_bytes(StatusCode::OK, body);
            if remounted.session_changed {
                apply(&mut response, &remounted.session);
            }
            response
        }
        Err(error) => {
            record(forward, RemountOutcome::of_error(&error));
            runtime_error_response(error)
        }
    }
}

fn record(forward: Option<&Arc<LivecellForward>>, outcome: RemountOutcome) {
    if let Some(forward) = forward {
        forward.metrics().record_remount(outcome);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_only_the_opaque_livecell_cookie() {
        assert_eq!(
            session_token("theme=dark; kxed_livecell_session=0123456789abcdef0123456789abcdef"),
            Some("0123456789abcdef0123456789abcdef")
        );
        assert_eq!(session_token("kxed_livecell_session=../../secret"), None);
    }

    #[test]
    fn accepts_pinned_session_tokens_and_rejects_broken_lengths() {
        let token = format!(
            "{}{}",
            "0123456789abcdef", "fedcba98765432100123456789abcdef"
        );
        assert_eq!(
            session_token(&format!("kxed_livecell_session={token}")),
            Some(token.as_str())
        );
        assert_eq!(session_token("kxed_livecell_session=short"), None);
        let too_long = format!("{token}0");
        assert_eq!(
            session_token(&format!("kxed_livecell_session={too_long}")),
            None
        );
    }
}
