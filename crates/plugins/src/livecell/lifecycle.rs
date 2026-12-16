use crate::i18n::I18nConfig;
use crate::livecell::assembly::{
    guard_mesh_topology, installed_mesh, validate_cross_limits, validate_endpoint,
};
use crate::livecell::builder::{default_catalog, i18n_setup_error};
use crate::livecell::{
    assets, capability, cluster, hardening, http, locale, route_authz, session_cookie, shutdown,
    socket, sweep, upload_scope,
};
use crate::livecell::{LivecellConfig, LivecellForward, LivecellMetricsSnapshot, LivecellPlugin};
use crate::livecell::{LivecellRuntime, LivecellSwitchMode};
use axum::extract::Json;
use axum::response::IntoResponse;
use kxed_core::command::StatSections;
use kxed_core::plugin::{
    HttpStage, Plugin, PluginBuild, PluginDeclaration, PluginError, PluginResult, PluginRun,
    PluginStop, ProcessLocalProbe,
};
use kxed_core::WsRoutes;
use std::sync::Arc;

#[cfg(feature = "livecell-object-store")]
use crate::livecell::object_upload;
#[cfg(feature = "livecell-fly-seaorm")]
use crate::livecell::FlyDatabaseAccountPlugin;
#[cfg(feature = "livecell-fly")]
use crate::livecell::{FlyAccountPlugin, FlyRecordAudit};

impl Plugin for LivecellPlugin {
    /// Livecell 的 start 读 SecurityPlugin 发布的策略（加固校验与代理声明），必须排在它之后。
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        #[cfg(any(
            feature = "livecell-security",
            all(feature = "livecell", feature = "security")
        ))]
        dependencies.after::<crate::security::SecurityPlugin>();
        #[cfg(any(feature = "livecell-auth", all(feature = "livecell", feature = "auth")))]
        dependencies.after::<crate::auth::AuthPlugin>();
        // Panel 的 access 经 FlyAccounts 校验：账户先于 page 装好，shutdown 时 page 先 drop 再卸载账户。
        #[cfg(feature = "livecell-fly")]
        {
            dependencies.after::<FlyAccountPlugin>();
            dependencies.after::<crate::livecell::FlyStatelessSpokePlugin>();
        }
        #[cfg(feature = "livecell-fly-seaorm")]
        dependencies.after::<FlyDatabaseAccountPlugin>();
        #[cfg(feature = "livecell-object-store")]
        if self.object_store_uploads {
            dependencies.require_capability::<crate::object_store::ObjectStoreCapability>();
        }
        // 注册了 I18nPlugin 时 handler 参数 RequestLanguage 用它的目录，Livecell 在它之后才判断要不要补一份。
        dependencies.after::<crate::i18n::I18nPlugin>();
    }

    fn check_type_config(probe: &ProcessLocalProbe) -> PluginResult {
        let section = probe.config::<LivecellConfig>()?;
        assets::check(section.assets())?;
        locale::check_unread_dir(probe)
    }

    fn routes(
        &self,
        _config: &kxed_core::ConfigRepository,
    ) -> PluginResult<Vec<kxed_core::command::RouteInfo>> {
        Ok(self.route_table())
    }

    /// auto 可能在运行期才打开，转发与恢复限额按「可能开启」校验。
    fn check_config(&self, probe: &ProcessLocalProbe) -> PluginResult {
        Self::check_type_config(probe)?;
        #[cfg(feature = "livecell-object-store")]
        if self.object_store_uploads {
            object_upload::check(probe)?;
        }
        validate_endpoint(&self.endpoint)?;
        for host in &self.hosts {
            http::normalize_host(host).map_err(PluginError::config)?;
        }
        #[cfg(any(feature = "livecell-auth", all(feature = "livecell", feature = "auth")))]
        check_public_paths(&self.endpoint, probe)?;
        self.runtime.config().validate()?;
        socket::validate_limits(self.runtime.config())?;
        let section = probe.config::<LivecellConfig>()?;
        hardening::validate_policy(&self.endpoint, section.content_security_policy())?;
        hardening::validate_body_limits(probe, &self.runtime.config())?;
        let (default_locale, supported) = probe
            .config::<I18nConfig>()?
            .locales()
            .map_err(|error| error.to_string())?;
        let fallback;
        let catalog = match &self.catalog {
            Some(catalog) => catalog,
            None => {
                fallback = default_catalog().map_err(i18n_setup_error)?;
                &fallback
            }
        };
        kxed_livecell::i18n::check_setup(catalog, &default_locale, &supported)
            .map_err(i18n_setup_error)?;
        validate_cross_limits(
            &section,
            &self.runtime.config(),
            section.forward().enabled != LivecellSwitchMode::Off,
            section.recovery().enabled != LivecellSwitchMode::Off,
        )
    }

    fn build(&mut self, ctx: &mut PluginBuild) -> PluginResult {
        let section = ctx.config::<LivecellConfig>()?;
        let (default_locale, supported) = ctx
            .config::<I18nConfig>()?
            .locales()
            .map_err(|error| error.to_string())?;
        let catalog = match self.catalog.take() {
            Some(catalog) => catalog,
            None => default_catalog().map_err(i18n_setup_error)?,
        };
        self.runtime
            .i18n(catalog, default_locale, supported)
            .map_err(i18n_setup_error)?;
        // 资产覆盖与前缀必须在 build 期落地：start 期 layout 会被 clone 进 LivecellForward 与 http::router，晚一步两者都拿不到。
        self.layout = crate::livecell::trace::install_document_hook(
            std::mem::take(&mut self.layout)
                .with_command_transport(section.command_transport())
                .with_push_transport(section.push_transport()),
        );
        ctx.register_trace_contributor(Arc::new(crate::livecell::trace::LivecellTraceContributor))?;
        assets::install_with_head(ctx, &mut self.layout, &self.endpoint, section.assets())?;
        ctx.provide(http::PageCsp(section.content_security_policy().to_string()))?;
        let mesh = installed_mesh(&ctx.app_state());
        guard_mesh_topology(&ctx.app_state(), mesh.as_ref())?;
        cluster::forward_mode(&section, &ctx.app_state())
            .should_build_forward(mesh.accepts_public_connections())
            .map_err(|error| error.to_string())?;
        // runner 在 build 装入，页面与 Panel 注册时声明的 procedure 名字在这里核对；调用要到 start 装入 AppCtx 后才可用。
        self.runtime.set_procedure_runner(Arc::new(
            crate::livecell::procedures::HostProcedures::new(self.app.clone()),
        ));
        self.runtime
            .check_procedures()
            .map_err(|error| PluginError::config(error.to_string()))?;
        let runtime = ctx.provide(self.runtime.clone())?;
        // WS 路由只能在 build 期挂上，而转发器到 start 期才存在：槽位在此占位，forward 激活时填充，为空时走纯本地路径。
        let forward_slot = ctx.provide(socket::ForwardSlot::new())?;
        let slot = forward_slot.clone();
        let uploads = capability::upload_deadlines(&*ctx.config_repository()?)?;
        let capability = capability::body(
            &self.runtime.config(),
            section.recovery().max_store_bytes,
            uploads,
        );
        let routes = ctx.require_state::<WsRoutes>()?;
        routes.ws_with_get(
            &self.endpoint,
            move |socket| socket::websocket(socket, runtime.clone(), slot.clone()),
            // limits 只有 build 期拿得到：GET 是浏览器唯一的能力发现入口，不返回它浏览器只能按硬编码常量截断请求。
            move |_request| {
                let body = capability.clone();
                async move { Json(body).into_response() }
            },
        )?;
        #[cfg(any(feature = "livecell-auth", all(feature = "livecell", feature = "auth")))]
        register_public_paths(&self.endpoint, ctx)?;
        Ok(())
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        self.app.install(kxed_core::AppCtx::new(ctx.app_state()));
        let runtime = ctx.require_state::<LivecellRuntime>()?;
        locale::provide_language_setup(&ctx, &runtime)?;
        let stats = runtime.clone();
        ctx.require_state::<StatSections>()?
            .register("livecell", move || stat_section(&stats.metrics_snapshot()))?;
        #[cfg(feature = "livecell-fly")]
        {
            let mut audit = FlyRecordAudit::new(
                ctx.config::<kxed_core::audit::AuditConfig>()?
                    .actor_id_kind(),
            );
            if let Some(actor_type) = ctx
                .app_state()
                .get::<crate::livecell::FlyAccounts>()
                .and_then(|accounts| accounts.audit_actor_type())
            {
                audit = audit.with_actor_type(actor_type);
            }
            ctx.provide(audit)?;
        }
        route_authz::install(&runtime, &ctx.app_state());
        #[cfg(feature = "livecell-object-store")]
        if self.object_store_uploads {
            object_upload::install(&ctx, &runtime)?;
        }
        upload_scope::guard(&runtime, &ctx.app_state())?;
        let section = ctx.config::<LivecellConfig>()?;
        // 两个限额只有这里拿得到：不注入 engine 就会停在默认值上，配置项与范围校验变成空承诺。
        runtime.set_host_limits(
            section.recovery().max_store_bytes,
            section.forward().max_pending_uploads,
        )?;
        let tasks = ctx.tasks()?;
        tasks.reserve_after_drain(
            shutdown::DRAIN_RESERVE_FRACTION,
            shutdown::DRAIN_RESERVE_FLOOR,
        );
        let slot = ctx.require_state::<socket::ForwardSlot>()?;
        slot.install_commands(tasks.clone());
        cluster::assemble(
            &ctx,
            cluster::ClusterInputs {
                runtime: &runtime,
                layout: &self.layout,
                mesh: installed_mesh(&ctx.app_state()),
                section: &section,
                slot: slot.clone(),
                tasks: &tasks,
            },
        )?;
        let local_gate = Arc::new(http::LocalGate::new(&section.forward()));
        let csp = hardening::csp_layer(&section)?;
        let hosts: std::collections::HashSet<String> = self
            .hosts
            .iter()
            .map(|host| http::normalize_host(host))
            .collect::<Result<_, _>>()
            .map_err(PluginError::config)?;
        let endpoint = self.endpoint.clone();
        let layout = self.layout.clone();
        let probe = ctx.process_local_probe()?;
        let app_config = ctx.config::<kxed_core::crypto::AppConfig>()?;
        let explicit_secure = probe.configured("livecell.session_cookie.secure")?;
        let secure_cookie = if explicit_secure {
            section.session_cookie().secure
        } else {
            app_config.is_https()
        };
        let cache_max_age = self.cache_max_age;
        let sweep_runtime = runtime.clone();
        let sweep_interval = runtime.sweep_interval();
        let stop = ctx.stop_token();
        ctx.spawn("livecell-page-sweep", async move {
            sweep::run(sweep_runtime, sweep_interval, stop).await;
            Ok(())
        })?;
        ctx.http_transform(HttpStage::ApplicationHooks, move |graphs| {
            let locale_runtime = runtime.clone();
            let router = http::router(
                &endpoint,
                runtime,
                layout,
                slot,
                local_gate,
                tasks,
                cache_max_age,
            );
            let router = locale::switch_route(router, &endpoint, locale_runtime, secure_cookie);
            let livecell = session_cookie::finalize(router, secure_cookie).layer(csp);
            if hosts.is_empty() {
                graphs.merge_main(livecell)
            } else {
                graphs.map_main(|main| http::mount_hosts(hosts, endpoint, livecell, main))
            }
        })
    }

    /// transport 在 begin_drain 停止接纳、到 drain 才关连接并等满窗口；Livecell 必须同一轮停止接纳，否则窗口期内经 mesh 转发的首屏、重挂与握手仍会在本机建新 page。已有 page 服务到 drain。
    async fn begin_drain(&mut self, ctx: PluginStop) -> PluginResult {
        self.runtime.begin_drain();
        if let Ok(forward) = ctx.require_state::<LivecellForward>() {
            forward.attachments().close();
        }
        Ok(())
    }

    async fn drain(&mut self, ctx: PluginStop) -> PluginResult {
        // drain 中的进程不再为远端连接保活 page：全部 attachment 立即回收，各节点的浏览器重连到存活节点后按 recovery 合同原地重挂。
        if let Ok(forward) = ctx.require_state::<LivecellForward>() {
            forward.attachments().reap_all();
        }
        Ok(())
    }

    async fn shutdown(&mut self, ctx: PluginStop) -> PluginResult {
        shutdown::run(&self.runtime, ctx)
            .await
            .map_err(|error| error.to_string().into())
    }
}

/// management `/stat` 的 `plugins.livecell` 段：page 只在持有它的进程里，各节点分别报告。
fn stat_section(stats: &LivecellMetricsSnapshot) -> serde_json::Value {
    serde_json::json!({
        "pages": stats.pages,
        "sessions": stats.sessions,
        "mount_capacity_reject_total": stats.mount_capacity_reject_total,
        "command_busy_reject_total": stats.command_busy_reject_total,
    })
}

/// 登录页与公开错误页加载的静态资产及语言切换路径统一登记为匿名；POST 命令、SSE 流与上传端点仍要求认证。
#[cfg(any(feature = "livecell-auth", all(feature = "livecell", feature = "auth")))]
fn public_static_paths(endpoint: &str) -> ([String; 1], [String; 4]) {
    let base = endpoint.trim_end_matches('/');
    (
        [format!("{base}/assets")],
        [
            format!("{base}/style.css"),
            format!("{base}/runtime.js"),
            format!("{base}/favicon.svg"),
            format!("{base}/locale"),
        ],
    )
}

#[cfg(any(feature = "livecell-auth", all(feature = "livecell", feature = "auth")))]
fn register_public_paths(endpoint: &str, ctx: &PluginBuild) -> PluginResult {
    let Some(paths) = ctx.app_state().get::<crate::auth::AnonymousPaths>() else {
        return Ok(());
    };
    let (prefixes, exacts) = public_static_paths(endpoint);
    for prefix in &prefixes {
        paths.register(prefix)?;
    }
    for exact in &exacts {
        paths.register_exact(exact)?;
    }
    Ok(())
}

#[cfg(any(feature = "livecell-auth", all(feature = "livecell", feature = "auth")))]
fn check_public_paths(endpoint: &str, probe: &ProcessLocalProbe) -> PluginResult {
    if !probe.is_registered::<crate::auth::AuthPlugin>() {
        return Ok(());
    }
    let auth = probe.config::<crate::auth::AuthConfig>()?;
    let (prefixes, exacts) = public_static_paths(endpoint);
    if let Some(conflict) = prefixes
        .iter()
        .chain(&exacts)
        .find(|path| auth.required_paths.contains(*path))
    {
        return Err(PluginError::config(format!(
            "path {conflict} is registered as anonymous/passthrough by a plugin and also listed in auth.required_paths: remove it from auth.required_paths"
        )));
    }
    Ok(())
}
