use super::{FlyAccountPlugin, FlyAccounts, FlyStatelessSpokePlugin};
use crate::livecell::Viewer;
use kxed_core::audit::{current_actor, Actor, ActorIdKind, ActorIdValue};
use kxed_livecell::fly::{AuditActorId, AuditStamp, RecordAudit, ResourceError};
use std::fmt;
use std::sync::Arc;

type ActorTypeResolver = Arc<dyn Fn(&Viewer) -> Option<Arc<str>> + Send + Sync>;

/// 把页面 viewer 换算成审计操作者。默认沿用 `viewer.guard()`，可通过 `with_actor_type` 或 `with_actor_type_resolver` 覆盖；模拟登录时取真实操作者，匿名页面沿用当前调用链操作者。
#[derive(Clone)]
pub struct FlyRecordAudit {
    kind: ActorIdKind,
    actor_type: Option<Arc<str>>,
    actor_type_resolver: Option<ActorTypeResolver>,
}

impl fmt::Debug for FlyRecordAudit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FlyRecordAudit")
            .field("kind", &self.kind)
            .field("actor_type", &self.actor_type)
            .field("has_resolver", &self.actor_type_resolver.is_some())
            .finish()
    }
}

impl FlyRecordAudit {
    pub fn new(kind: ActorIdKind) -> Self {
        Self {
            kind,
            actor_type: None,
            actor_type_resolver: None,
        }
    }

    /// 显式指定写入审计列与越权审计行的操作者类型（如 `"employee"`）；缺省沿用 `viewer.guard()`。
    pub fn with_actor_type(mut self, actor_type: impl Into<Arc<str>>) -> Self {
        self.actor_type = Some(actor_type.into());
        self
    }

    /// 按当前 `Viewer` 动态解析审计操作者类型；返回 `None` 时回退到 `with_actor_type` 配置或 `viewer.guard()`。
    pub fn with_actor_type_resolver<F>(mut self, resolver: F) -> Self
    where
        F: Fn(&Viewer) -> Option<Arc<str>> + Send + Sync + 'static,
    {
        self.actor_type_resolver = Some(Arc::new(resolver));
        self
    }

    /// 已配置的固定操作者类型；未配置时返回 `None`（沿用 `viewer.guard()`）。
    pub fn actor_type(&self) -> Option<&str> {
        self.actor_type.as_deref()
    }

    /// 将当前页面 viewer 解析为审计 `Actor`；供手写写路径与 `SeaOrmStore` 共用同一操作者口径。
    pub fn actor(&self, viewer: &Viewer) -> Result<Actor, ResourceError> {
        self.resolve_actor(viewer).map_err(|reason| {
            tracing::warn!(
                target: "kxed::livecell",
                %reason,
                "Fly record audit rejected the viewer"
            );
            ResourceError::failed("The acting user cannot be recorded")
        })
    }

    pub(crate) fn resolve_actor(&self, viewer: &Viewer) -> Result<Actor, String> {
        match viewer.impersonator().or(viewer.subject()) {
            Some(subject) => {
                let resolved = self
                    .actor_type_resolver
                    .as_ref()
                    .and_then(|resolver| resolver(viewer));
                let actor_type = resolved
                    .as_deref()
                    .or(self.actor_type.as_deref())
                    .or(viewer.guard())
                    .ok_or_else(|| "viewer subject has no guard".to_string())?;
                Actor::new(actor_type, subject).map_err(|error| error.to_string())
            }
            None => Ok(current_actor()),
        }
    }
}

impl RecordAudit for FlyRecordAudit {
    fn stamp(&self, viewer: &Viewer) -> Result<AuditStamp, ResourceError> {
        let stamp = self
            .resolve_actor(viewer)
            .and_then(|actor| actor.stamp(self.kind).map_err(|error| error.to_string()))
            .map_err(|reason| {
                tracing::warn!(
                    target: "kxed::livecell",
                    %reason,
                    "Fly record audit rejected the viewer"
                );
                ResourceError::failed("The acting user cannot be recorded")
            })?;
        let actor_id = match stamp.id {
            ActorIdValue::Int(id) => AuditActorId::Int(id),
            ActorIdValue::Uuid(id) => AuditActorId::Uuid(id.into_bytes()),
            ActorIdValue::Text(id) => AuditActorId::Text(id),
        };
        Ok(AuditStamp {
            actor_type: stamp.actor_type,
            actor_id,
        })
    }
}

impl FlyAccounts {
    /// 显式指定 Fly 记录审计与越权拒绝审计的操作者类型（如 `"employee"`）；缺省沿用 `viewer.guard()`。
    #[must_use]
    pub fn with_audit_actor_type(mut self, actor_type: impl Into<String>) -> Self {
        self.audit_actor_type = Some(Arc::from(actor_type.into()));
        self
    }

    /// 当前生效的审计操作者类型：启动后读取共享状态，启动前读取显式配置。
    pub fn audit_actor_type(&self) -> Option<Arc<str>> {
        if let Ok(installed) = self.installed() {
            return installed.audit_actor_type.clone();
        }
        self.audit_actor_type.clone()
    }

    /// 构造与当前 `FlyAccounts` 审计操作者类型配置一致的 [`FlyRecordAudit`]。
    pub fn record_audit(&self, kind: ActorIdKind) -> FlyRecordAudit {
        let audit = FlyRecordAudit::new(kind);
        match self.audit_actor_type() {
            Some(actor_type) => audit.with_actor_type(actor_type),
            None => audit,
        }
    }
}

impl FlyAccountPlugin {
    /// 同 [`FlyAccounts::with_audit_actor_type`]：统一设置 `FlyRecordAudit` 与越权审计行的操作者类型。
    pub fn with_audit_actor_type(self, actor_type: impl Into<String>) -> Self {
        let actor_type = actor_type.into();
        self.map_accounts(|accounts| accounts.with_audit_actor_type(actor_type))
    }
}

#[cfg(feature = "livecell-fly-seaorm")]
impl super::FlyDatabaseAccountPlugin {
    /// 同 [`FlyAccounts::with_audit_actor_type`]：统一设置 `FlyRecordAudit` 与越权审计行的操作者类型。
    pub fn with_audit_actor_type(self, actor_type: impl Into<String>) -> Self {
        let actor_type = actor_type.into();
        self.with_accounts(|accounts| accounts.with_audit_actor_type(actor_type))
    }
}

impl FlyStatelessSpokePlugin {
    /// 同 [`FlyAccounts::with_audit_actor_type`]：统一设置 `FlyRecordAudit` 与越权审计行的操作者类型。
    pub fn with_audit_actor_type(mut self, actor_type: impl Into<String>) -> Self {
        self.routes = self.routes.with_audit_actor_type(actor_type);
        self
    }
}

/// 向宿主 [`kxed_core::AppCtx`] 登记审计日志展示配置（业务实体类型显示名与按页批量记录标识解析器）。
/// 通常在 `FlyAccountPlugin::with_panels_ctx` 内与 `AuditLogResource::new()` 一并登记。
pub fn register_audit_log_presenter(
    ctx: &kxed_core::AppCtx,
    presenter: kxed_livecell::fly::ops::AuditLogPresenter,
) -> kxed_core::plugin::PluginResult {
    ctx.app_state()
        .insert("kxed::fly::audit_log_presenter", presenter)?;
    Ok(())
}
