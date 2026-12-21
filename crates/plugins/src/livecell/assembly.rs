//! Livecell plugin 的装配辅助：mesh 取用、端点与跨限额校验、身份换算与 attachment 回收器。

use super::config::LivecellConfig;
use super::forward::LivecellAttachments;
use super::mesh::{InstalledLivecellMesh, LivecellMesh};
use kxed_core::audit::{within_actor, Actor};
use kxed_core::plugin::{AppState, PluginResult, PluginRun};
use kxed_core::{AppErr, Identity, ProcessTopology, RequestContext};
use kxed_livecell::Viewer;
use std::sync::Arc;

/// host 没有注入 mesh 就是单进程部署：直接取本地实现，plugin 不必为 N=1 与 N>1 分出两条代码路径。
pub(crate) fn installed_mesh(state: &AppState) -> Arc<dyn LivecellMesh> {
    state
        .get::<InstalledLivecellMesh>()
        .unwrap_or_else(|| Arc::new(InstalledLivecellMesh::local()))
        .inner()
}

/// N>1 却拿到本地 mesh，说明 host 漏了注入。
/// 此时 page 只在本进程可见，归属其他进程的请求一律 NoRoute，属于无信号静默分区，必须在 build 期拒停。
pub(crate) fn guard_mesh_topology(state: &AppState, mesh: &dyn LivecellMesh) -> PluginResult {
    let clustered = state
        .get::<ProcessTopology>()
        .is_some_and(|topology| topology.is_clustered());
    if clustered && !mesh.is_cluster_configured() {
        return Err(
            "Livecell runs in a clustered process without an installed mesh: the host must provide InstalledLivecellMesh before registering LivecellPlugin"
                .into(),
        );
    }
    Ok(())
}

/// attachment 回收器：peer 离开 live 集合与 keepalive 停止（ttl 过期）的清理都由这个周期任务执行，间隔取 connection_idle_timeout 的三分之一。
pub(crate) fn spawn_attach_reaper(
    ctx: &PluginRun,
    attachments: Arc<LivecellAttachments>,
    connection_idle_timeout: std::time::Duration,
) -> PluginResult {
    let interval = (connection_idle_timeout / 3).max(std::time::Duration::from_secs(1));
    let stop = ctx.stop_token();
    ctx.spawn("livecell-attach-reaper", async move {
        loop {
            tokio::select! {
                _ = stop.cancelled() => return Ok(()),
                _ = tokio::time::sleep(interval) => {}
            }
            attachments.reap();
        }
    })
}

pub(super) fn validate_cross_limits(
    section: &LivecellConfig,
    limits: &kxed_livecell::LivecellLimits,
    may_forward: bool,
    may_recover: bool,
) -> PluginResult {
    let forward = section.forward();
    let recovery = section.recovery();
    if may_forward {
        if forward.stream_budget_bytes < limits.max_response_bytes {
            return Err(
                "livecell.forward.stream_budget_bytes must be >= the engine max_response_bytes"
                    .into(),
            );
        }
        if forward.max_channels > limits.max_pages {
            return Err("livecell.forward.max_channels must be <= the engine max_pages".into());
        }
        if forward.max_attachments > limits.max_pages {
            return Err("livecell.forward.max_attachments must be <= the engine max_pages".into());
        }
    }
    if may_recover && recovery.max_store_bytes > limits.max_html_bytes {
        return Err(
            "livecell.recovery.max_store_bytes must be <= the engine max_html_bytes".into(),
        );
    }
    Ok(())
}

pub(super) fn validate_endpoint(endpoint: &str) -> PluginResult {
    if endpoint.starts_with('/') && endpoint.len() > 1 && !endpoint.contains('?') {
        Ok(())
    } else {
        Err("Livecell endpoint must be an absolute path without a query".into())
    }
}

pub(crate) fn viewer(identity: Option<&Identity>) -> Viewer {
    match identity {
        Some(identity) => {
            let mut viewer =
                Viewer::authenticated(identity.subject()).with_guard(identity.guard().as_str());
            if let Some(session) = identity.auth_session() {
                viewer = viewer.with_auth_session(session);
            } else if identity.scheme() == "sso" {
                viewer = viewer.with_sso_session_id(identity.metadata("sso_session_id"));
            }
            if let Some(operator) = identity.impersonator() {
                viewer = viewer.with_impersonator(operator.subject());
            }
            match identity.tenant() {
                Some(tenant) => viewer.with_tenant(tenant),
                None => viewer,
            }
        }
        None => Viewer::anonymous(),
    }
}

pub(crate) fn viewer_for_request(
    request: Option<&RequestContext>,
    identity: Option<&Identity>,
) -> Viewer {
    let mut viewer = viewer(identity);
    let Some(request) = request else {
        return viewer;
    };
    if let Some(authorizer) = request.authorizer() {
        viewer = viewer.with_authorizer(authorizer);
    }
    if !viewer.is_authenticated() {
        return viewer;
    }
    let same_primary = match (request.identity().as_deref(), identity) {
        (Some(primary), Some(current)) => {
            primary.guard() == current.guard() && primary.subject() == current.subject()
        }
        _ => false,
    };
    if same_primary {
        if let Some(principal) = request.principal() {
            if viewer.subject() == Some(principal.id()) {
                viewer = viewer.with_principal(principal);
            }
        }
    }
    let auth_ctx = if same_primary {
        let mut ctx = request.auth_context();
        if let Some(identity) = identity {
            ctx.fill_missing_from(kxed_core::auth::AuthContext::from_identity(identity));
        }
        ctx
    } else if let Some(identity) = identity {
        let mut ctx = kxed_core::auth::AuthContext::from_identity(identity);
        let req_auth = request.auth_context();
        if ctx.client_ip.is_none() {
            ctx.client_ip = req_auth.client_ip;
        }
        if ctx.request_id.is_none() {
            ctx.request_id = req_auth.request_id;
        }
        ctx
    } else {
        request.auth_context()
    };
    viewer.with_auth_context(auth_ctx)
}

/// [`guard_viewer`] 加上客户端地址与统一安全上下文富化（强类型 `PrincipalUid`、`AuthContext`、`Authorizer`），
/// 确保首屏、HTTP POST 命令、上传、导出与 `RequestViewer` 产出的 `Viewer` 身份完全一致。
pub(crate) fn ctx_viewer(ctx: &kxed_core::AppCtx, guard: Option<&str>) -> Result<Viewer, AppErr> {
    let viewer = guard_viewer(ctx.request_context(), guard)?.with_client_ip(ctx.client_ip());
    let identity = ctx.request_context().and_then(|req| match guard {
        Some(g) => req.identity_of(g),
        None => req.identity(),
    });
    Ok(crate::livecell::viewer_grants::enrich_viewer_sync(
        &ctx.app_state(),
        viewer,
        identity.as_deref(),
    ))
}

/// 页面按 guard 取 viewer：给定 guard 时只看该 guard 的身份，未登录也记下 guard；没有 guard 时取请求的 primary 身份。
/// auth 标记该 guard 的认证存储不可用时返回 503，不构造匿名 viewer，否则 page 比对失败成 403，浏览器把已登录用户整页重载。
pub(crate) fn guard_viewer(
    request: Option<&RequestContext>,
    guard: Option<&str>,
) -> Result<Viewer, AppErr> {
    let unavailable = request.is_some_and(|request| match guard {
        Some(guard) => request.is_identity_unavailable_of(guard),
        None => request.is_identity_unavailable(),
    });
    if unavailable {
        return Err(identity_unavailable());
    }
    let viewer = match guard {
        Some(guard) => {
            let identity = request.and_then(|request| request.identity_of(guard));
            match identity {
                Some(identity) => viewer_for_request(request, Some(&identity)),
                None => Viewer::anonymous().with_guard(guard),
            }
        }
        None => viewer_for_request(
            request,
            request.and_then(RequestContext::identity).as_deref(),
        ),
    };
    // 错误结果页按它显示请求编号：首屏、HTTP 命令与 WebSocket 握手都经这里，编号都能在请求日志里查到。
    Ok(match request {
        Some(request) => viewer.with_request_id(request.request_id()),
        None => viewer,
    })
}

pub(crate) fn identity_unavailable() -> AppErr {
    AppErr::authentication_unavailable()
}

/// 首屏路径所属的 guard：由 AuthPlugin 的 `auth.guard_paths` 决定；没有 AuthPlugin 时为空，viewer 取请求 primary 身份；路径无法唯一解码时与 auth layer 一样回 400。
pub(crate) fn page_guard(state: &AppState, path: &str) -> Result<Option<String>, AppErr> {
    #[cfg(any(feature = "livecell-auth", all(feature = "livecell", feature = "auth")))]
    if let Some(guards) = state.get::<crate::auth::AuthGuards>() {
        let guard = guards.guard_for_path(path).ok_or_else(|| {
            AppErr::bad_request("ambiguous request path").with_code("invalid_request_path")
        })?;
        return Ok(Some(guard.to_string()));
    }
    let _ = (state, path);
    Ok(None)
}

/// 组件回调以页面 viewer 作为审计操作者：跨节点转发与服务端推送没有 HTTP 请求作用域，本地 WebSocket 的升级请求 primary guard 也不一定是页面的 guard；模拟登录时记真实操作者。
pub(crate) fn as_viewer<F: std::future::Future>(
    runtime: &kxed_livecell::LivecellRuntime,
    viewer: &Viewer,
    future: F,
) -> impl std::future::Future<Output = F::Output> {
    as_settled_viewer(runtime, viewer, None, future)
}

/// WebSocket 帧已在 `access::authorize` 复查过页面 guard 的会话，同一会话的操作者直接取这份身份，不再读一次认证存储。
pub(crate) fn as_checked_viewer<F: std::future::Future>(
    runtime: &kxed_livecell::LivecellRuntime,
    viewer: &Viewer,
    checked: Option<&kxed_core::Identity>,
    future: F,
) -> impl std::future::Future<Output = F::Output> {
    let actor = checked
        .filter(|identity| {
            viewer.impersonator().is_none()
                && viewer.subject() == Some(identity.subject())
                && viewer.auth_session().is_some()
                && viewer.auth_session() == identity.auth_session()
        })
        .map(Actor::from_identity);
    as_settled_viewer(runtime, viewer, actor, future)
}

tokio::task_local! {
    static SETTLED: (Viewer, Actor);
}

/// 同一 viewer 的嵌套作用域与 `carry_settled` 带过 spawn 的命令沿用外层定下的操作者，一个入站帧只核对一次会话。
fn as_settled_viewer<F: std::future::Future>(
    runtime: &kxed_livecell::LivecellRuntime,
    viewer: &Viewer,
    actor: Option<Actor>,
    future: F,
) -> impl std::future::Future<Output = F::Output> {
    let state = crate::livecell::procedures::HostProcedures::app_state_of(runtime);
    let viewer = viewer.clone();
    let actor = actor.or_else(|| {
        SETTLED
            .try_with(|(seen, actor)| (*seen == viewer).then(|| actor.clone()))
            .ok()
            .flatten()
    });
    crate::livecell::viewer_identity::within_turn(Box::pin(async move {
        let actor = match actor {
            Some(actor) => actor,
            None => actor_of(state.as_ref(), &viewer).await,
        };
        SETTLED
            .scope((viewer, actor.clone()), within_actor(actor, future))
            .await
    }))
}

/// 命令 spawn 进 task group 后 task-local 不跟过去，这里把外层定下的操作者带进新任务。
pub(crate) fn carry_settled<F: std::future::Future>(
    future: F,
) -> impl std::future::Future<Output = F::Output> {
    let settled = SETTLED.try_with(Clone::clone).ok();
    async move {
        match settled {
            Some(settled) => SETTLED.scope(settled, future).await,
            None => future.await,
        }
    }
}

/// 有认证存储时操作者取自核对过的 `Identity`；凭据失效或存储不可用时只记 guard、不记 subject，不落成 viewer 自称的用户，也不落成 system。
/// 没有认证存储时 viewer 是宿主自己构造的，按它的字段记。
async fn actor_of(state: Option<&kxed_core::plugin::AppState>, viewer: &Viewer) -> Actor {
    let (Some(guard), Some(subject)) = (viewer.guard(), viewer.impersonator().or(viewer.subject()))
    else {
        return Actor::system();
    };
    let Some(state) = state.filter(|state| {
        state
            .get::<kxed_runtime::procedure::IdentityResolution>()
            .is_some()
    }) else {
        return Actor::new(guard, subject).unwrap_or_else(|_| Actor::system());
    };
    let verified = if viewer.auth_session().is_some()
        || crate::livecell::viewer_identity::is_verified_stateless_sso(state, viewer).await
    {
        crate::livecell::viewer_identity::resolve(state, viewer, None).await
    } else {
        Ok(None)
    };
    match verified {
        Ok(Some(identity)) => Actor::from_identity(&identity),
        _ => Actor::anonymous(guard).unwrap_or_else(|_| Actor::system()),
    }
}

/// `detail` 是组件依赖故障、内部错误或上传 handler 的原始错误串，不上 wire；宿主是它唯一的去处。
/// 没有 detail 的组件错误是给用户的业务结论，只记 debug。
pub(crate) fn log_command_error(
    warnings: &kxed_livecell::WarnWindow,
    error: &kxed_livecell::CommandError,
) {
    let Some(detail) = &error.detail else {
        tracing::debug!(target: "kxed::livecell", code = %error.code, operation_index = error.operation_index, command_target = %error.target, "{}", error.message);
        return;
    };
    if let Some(suppressed) = warnings.admit() {
        tracing::warn!(
            target: "kxed::livecell",
            code = %error.code,
            operation_index = error.operation_index,
            command_target = %error.target,
            error = %detail,
            suppressed,
            "{}",
            error.message
        );
    }
}
