use crate::auth::{AuthCapability, AuthConfig, AuthGuards};
use crate::authz::engine::compile;
use crate::authz::layer::transform;
use crate::authz::{
    AuthorizationConfig, AuthorizationError, AuthorizationMetrics, AuthorizationOutcome as Outcome,
    AuthorizationService,
};
use kxed_core::access::GuardAccessRegistry;
use kxed_core::plugin::{
    HttpStage, Plugin, PluginCapability, PluginDeclaration, PluginError, PluginResult, PluginRun,
    ProcessLocalProbe,
};
use kxed_core::{AppCtx, AppErr, Identity};
use kxed_runtime::procedure::{ProcedureAuthorizer, ProcedureDescriptor};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

/// 声明路由与动作授权层已安装的能力标记。
pub struct AuthorizationCapability;

impl PluginCapability for AuthorizationCapability {
    const HINT: Option<kxed_core::plugin::CapabilityHint> = Some(
        kxed_core::plugin::CapabilityHint::new("AuthorizationPlugin::new()", "authz"),
    );
}

/// 编译 `authorization` 策略索引并挂载 HTTP 与 Procedure 授权中间件的插件。
#[derive(Default)]
pub struct AuthorizationPlugin;

impl AuthorizationPlugin {
    /// 创建 [`AuthorizationPlugin`] 实例。
    pub fn new() -> Self {
        Self
    }
}

impl Plugin for AuthorizationPlugin {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies
            .require_capability::<AuthCapability>()
            .provide_capability::<AuthorizationCapability>();
    }

    /// `AuthPlugin` 的默认 guard 就是 `auth.default_guard`，策略编译与 start 同一结论；undeclared guard 要看 `AuthGuards` 实例，留在 start。
    fn check_type_config(probe: &ProcessLocalProbe) -> PluginResult {
        let auth = probe.config::<AuthConfig>()?;
        compile(
            &*probe.config::<AuthorizationConfig>()?,
            &auth.default_guard,
        )
        .map(drop)
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let config = ctx.config::<AuthorizationConfig>()?;
        let auth = ctx.config::<AuthConfig>()?;
        // 其他认证 plugin 提供 AuthCapability 时没有 AuthGuards，只能沿用 auth 配置的默认 guard。
        let mut declared = Vec::new();
        let auth_guards = ctx.require_state::<AuthGuards>().ok();
        let default = match &auth_guards {
            Some(guards) => {
                declared.extend(guards.declared().cloned());
                let named = config
                    .policies
                    .iter()
                    .filter_map(|rule| rule.guard.as_ref());
                let grouped = config
                    .grouping
                    .iter()
                    .filter_map(|rule| rule.guard.as_ref());
                let mut named = named.chain(grouped);
                if let Some(guard) = named.find(|guard| !guards.is_declared(guard.as_str())) {
                    return Err(PluginError::config(format!(
                        "authorization names undeclared guard {guard}"
                    )));
                }
                guards.default_guard().clone()
            }
            None => auth.default_guard.clone(),
        };
        let access = ctx.require_state::<GuardAccessRegistry>().ok();
        let probe = ctx.process_local_probe()?;
        let transports = probe
            .published::<kxed_runtime::procedure::ProcedureTransportEndpoint>()
            .cloned()
            .collect();
        let service = AuthorizationService::build(
            config.as_ref(),
            &default,
            access,
            auth_guards,
            transports,
        )?;
        declared.extend(service.policy_guards().cloned());
        let metrics = ctx.provide(AuthorizationMetrics::new(default, declared))?;
        let service = ctx.provide(service)?;
        let hook: Arc<dyn ProcedureAuthorizer> = Arc::new(ProcedureGate {
            service: service.clone(),
            metrics: metrics.clone(),
        });
        ctx.provide(hook)?;
        ctx.http_transform(HttpStage::Authorization, transform(service, metrics))
    }
}

struct ProcedureGate {
    service: Arc<AuthorizationService>,
    metrics: Arc<AuthorizationMetrics>,
}

impl ProcedureAuthorizer for ProcedureGate {
    fn authorize<'a>(
        &'a self,
        _ctx: &'a AppCtx,
        who: Option<&'a Identity>,
        descriptor: &'static ProcedureDescriptor,
    ) -> Pin<Box<dyn Future<Output = Result<(), AppErr>> + Send + 'a>> {
        Box::pin(async move {
            let path = format!("/_rpc/{}", descriptor.name);
            if self
                .service
                .is_public_request(&axum::http::Method::POST, &path, &path)
            {
                return Ok(());
            }
            let Some(identity) = who else {
                self.metrics.record(None, Outcome::Unauthorized);
                return Err(AppErr::unauthorized());
            };
            let decision = self.service.decide(identity, &path, "POST").await;
            let (outcome, error) = match decision {
                Ok(true) => (Outcome::Allow, None),
                Ok(false) | Err(AuthorizationError::Forbidden) => {
                    (Outcome::Deny, Some(AppErr::forbidden()))
                }
                Err(AuthorizationError::InvalidRequest) => {
                    (Outcome::BadRequest, Some(AppErr::forbidden()))
                }
                Err(AuthorizationError::GrantsUnavailable) => (
                    Outcome::Unavailable,
                    Some(AppErr::authorization_unavailable()),
                ),
                Err(AuthorizationError::GrantsInvalid) => (
                    Outcome::Deny,
                    Some(AuthorizationError::GrantsInvalid.into()),
                ),
            };
            self.metrics.record(Some(identity.guard()), outcome);
            match error {
                None => Ok(()),
                Some(error) => Err(error),
            }
        })
    }
}
