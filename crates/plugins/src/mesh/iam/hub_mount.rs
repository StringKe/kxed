use crate::mesh::handlers::MeshHandlers;
use crate::mesh::iam::hub::MeshIamHub;
use crate::mesh::iam::types::{AppManifest, RegisterAppAck, ResolveAccessRequest};
use crate::mesh::iam::{RPC_LIST_APPS, RPC_REGISTER_APP, RPC_RESOLVE_ACCESS};
use crate::mesh::types::MeshCaller;
#[cfg(any(feature = "mesh-iam-sql", feature = "mesh-iam-redis"))]
use kxed_core::plugin::PluginError;
use kxed_core::plugin::{
    PluginBuild, PluginDeclaration, PluginResult, PluginRun, ProcessLocalProbe,
};
use kxed_core::AppErr;
use std::sync::{Arc, OnceLock};

pub(crate) struct IamHubMount {
    mode: HubMountMode,
    slot: Arc<OnceLock<MeshIamHub>>,
}

enum HubMountMode {
    Ready(MeshIamHub),
    #[cfg(feature = "mesh-iam-sql")]
    Sql,
    #[cfg(feature = "mesh-iam-redis")]
    Redis,
}

impl IamHubMount {
    pub(crate) fn ready(hub: MeshIamHub) -> Self {
        let slot = Arc::new(OnceLock::new());
        let _ = slot.set(hub.clone());
        Self {
            mode: HubMountMode::Ready(hub),
            slot,
        }
    }

    #[cfg(feature = "mesh-iam-sql")]
    pub(crate) fn sql() -> Self {
        Self {
            mode: HubMountMode::Sql,
            slot: Arc::new(OnceLock::new()),
        }
    }

    #[cfg(feature = "mesh-iam-redis")]
    pub(crate) fn redis() -> Self {
        Self {
            mode: HubMountMode::Redis,
            slot: Arc::new(OnceLock::new()),
        }
    }

    pub(crate) fn install_handlers(&self, handlers: &mut MeshHandlers) {
        let reg_slot = Arc::clone(&self.slot);
        handlers.insert_call(
            RPC_REGISTER_APP,
            move |_caller: MeshCaller, manifest: AppManifest| {
                let slot = Arc::clone(&reg_slot);
                async move {
                    let hub = require_hub(&slot)?;
                    let app_slug = manifest.app_slug.clone();
                    hub.register_app_from_spoke(manifest)
                        .await
                        .map_err(AppErr::from)?;
                    Ok(RegisterAppAck { app_slug })
                }
            },
        );

        let resolve_slot = Arc::clone(&self.slot);
        handlers.insert_call(
            RPC_RESOLVE_ACCESS,
            move |_caller: MeshCaller, req: ResolveAccessRequest| {
                let slot = Arc::clone(&resolve_slot);
                async move {
                    let hub = require_hub(&slot)?;
                    hub.resolve_local_in_tenant(&req.user_id, &req.tenant_id, &req.app_slug)
                        .await
                        .map_err(AppErr::from)
                }
            },
        );

        let list_slot = Arc::clone(&self.slot);
        handlers.insert_call(RPC_LIST_APPS, move |_caller: MeshCaller, _req: ()| {
            let slot = Arc::clone(&list_slot);
            async move {
                let hub = require_hub(&slot)?;
                hub.registered_apps().await.map_err(AppErr::from)
            }
        });
    }

    pub(crate) fn declare(&self, declaration: &mut PluginDeclaration) {
        let _ = declaration;
        match &self.mode {
            HubMountMode::Ready(_) => {}
            #[cfg(feature = "mesh-iam-sql")]
            HubMountMode::Sql => {
                declaration.after::<crate::seaorm::SeaOrmPlugin>();
                #[cfg(feature = "seaorm-migration")]
                declaration.publish(crate::seaorm::PluginMigrations::new(
                    "mesh_iam",
                    crate::seaorm::PRIORITY_PLUGIN,
                    crate::mesh::iam::iam_migrations,
                ));
            }
            #[cfg(feature = "mesh-iam-redis")]
            HubMountMode::Redis => {
                declaration.after::<crate::redis::RedisPlugin>();
            }
        }
    }

    pub(crate) fn check_config(&self, probe: &ProcessLocalProbe) -> PluginResult {
        let _ = probe;
        match &self.mode {
            HubMountMode::Ready(_) => Ok(()),
            #[cfg(feature = "mesh-iam-sql")]
            HubMountMode::Sql => {
                if probe.is_registered::<crate::seaorm::SeaOrmPlugin>() {
                    Ok(())
                } else {
                    Err(PluginError::message(
                        "MeshPlugin::with_iam_hub_sql requires SeaOrmPlugin: register SeaOrmPlugin and set database.url",
                    ))
                }
            }
            #[cfg(feature = "mesh-iam-redis")]
            HubMountMode::Redis => {
                if crate::redis::RedisPlugin::provides_pool(probe)? {
                    Ok(())
                } else {
                    Err(PluginError::message(
                        "MeshPlugin::with_iam_hub_redis requires redis.url: register RedisPlugin and set redis.url",
                    ))
                }
            }
        }
    }

    pub(crate) fn provide_on_build(&self, ctx: &mut PluginBuild) -> PluginResult {
        match &self.mode {
            HubMountMode::Ready(hub) => {
                ctx.provide(hub.clone())?;
            }
            #[cfg(any(feature = "mesh-iam-sql", feature = "mesh-iam-redis"))]
            _ => {}
        }
        Ok(())
    }

    pub(crate) async fn resolve_on_start(&self, ctx: &PluginRun) -> PluginResult {
        let _ = ctx;
        match &self.mode {
            HubMountMode::Ready(_) => Ok(()),
            #[cfg(feature = "mesh-iam-sql")]
            HubMountMode::Sql => {
                let db = ctx.require_state::<sea_orm::DatabaseConnection>()?;
                crate::mesh::iam::SqlIamStore::migrate(&db)
                    .await
                    .map_err(|err| PluginError::context("mesh iam sql migration", err))?;
                let hub = MeshIamHub::new(Arc::new(crate::mesh::iam::SqlIamStore::new(db)));
                let _ = self.slot.set(hub.clone());
                ctx.provide(hub)?;
                Ok(())
            }
            #[cfg(feature = "mesh-iam-redis")]
            HubMountMode::Redis => {
                let pool = ctx.require_state::<crate::redis::RedisPool>()?;
                let store = match ctx
                    .config::<kxed_core::crypto::AppConfig>()
                    .ok()
                    .and_then(|cfg| cfg.effective_slug())
                {
                    Some(slug) => crate::mesh::iam::RedisIamStore::for_app((*pool).clone(), &slug),
                    None => crate::mesh::iam::RedisIamStore::new((*pool).clone()),
                };
                let hub = MeshIamHub::new(Arc::new(store));
                let _ = self.slot.set(hub.clone());
                ctx.provide(hub)?;
                Ok(())
            }
        }
    }
}

fn require_hub(slot: &OnceLock<MeshIamHub>) -> Result<MeshIamHub, AppErr> {
    slot.get().cloned().ok_or_else(|| {
        AppErr::from(crate::mesh::iam::IamError::Unavailable {
            message: "mesh iam hub is not started yet".to_owned(),
        })
    })
}

impl crate::mesh::MeshPlugin {
    /// 挂载跨应用统一身份与 RBAC 总台（Hub），自动注册 `iam.*` RPC 处理器。
    #[cfg_attr(docsrs, doc(cfg(feature = "mesh-iam")))]
    #[must_use]
    pub fn with_iam_hub(mut self, hub: MeshIamHub) -> Self {
        let mount = IamHubMount::ready(hub);
        mount.install_handlers(&mut self.handlers);
        self.iam_hub = Some(mount);
        self
    }

    /// 延迟装配基于 `SeaOrmPlugin` 的 SQL 统一身份与 RBAC 总台（`start` 阶段自动建表并取连接）。
    #[cfg(feature = "mesh-iam-sql")]
    #[cfg_attr(docsrs, doc(cfg(feature = "mesh-iam-sql")))]
    #[must_use]
    pub fn with_iam_hub_sql(mut self) -> Self {
        let mount = IamHubMount::sql();
        mount.install_handlers(&mut self.handlers);
        self.iam_hub = Some(mount);
        self
    }

    /// 延迟装配基于 `RedisPlugin` 的 Redis / Valkey 统一身份与 RBAC 总台（`start` 阶段自动取连接池并按 `app.slug` 隔离）。
    #[cfg(feature = "mesh-iam-redis")]
    #[cfg_attr(docsrs, doc(cfg(feature = "mesh-iam-redis")))]
    #[must_use]
    pub fn with_iam_hub_redis(mut self) -> Self {
        let mount = IamHubMount::redis();
        mount.install_handlers(&mut self.handlers);
        self.iam_hub = Some(mount);
        self
    }

    /// 挂载跨应用统一身份与 RBAC 子站（Spoke），自动注册 `iam.invalidate` 缓存驱逐通知处理器与自动注册任务。
    #[cfg_attr(docsrs, doc(cfg(feature = "mesh-iam")))]
    #[must_use]
    pub fn with_iam_spoke(mut self, spoke: crate::mesh::iam::MeshIamSpoke) -> Self {
        spoke.install_handlers(&mut self.handlers);
        self.iam_spoke = Some(spoke);
        self
    }
}

#[cfg(test)]
mod tests {
    use crate::mesh::{MeshConfig, MeshPlugin};
    use kxed_core::plugin::{Plugin, ProcessLocalProbe};
    use kxed_core::ConfigLoader;

    fn enabled_mesh_config() -> MeshConfig {
        MeshConfig {
            enabled: true,
            psk: Some(kxed_core::Secret::from("0123456789abcdef0123456789abcdef")),
            ..MeshConfig::default()
        }
    }

    #[cfg(feature = "mesh-iam-sql")]
    #[test]
    fn with_iam_hub_sql_requires_seaorm_plugin() {
        let plugin = MeshPlugin::new()
            .with_config(enabled_mesh_config())
            .with_iam_hub_sql();
        let config = ConfigLoader::new().load().expect("load default config");
        let probe = ProcessLocalProbe::new(config, vec![]);
        let err = plugin
            .check_config(&probe)
            .expect_err("with_iam_hub_sql must fail without SeaOrmPlugin")
            .to_string();
        assert!(err.contains("SeaOrmPlugin"), "{err}");
    }

    #[cfg(feature = "mesh-iam-redis")]
    #[test]
    fn with_iam_hub_redis_requires_redis_plugin() {
        let plugin = MeshPlugin::new()
            .with_config(enabled_mesh_config())
            .with_iam_hub_redis();
        let config = ConfigLoader::new().load().expect("load default config");
        let probe = ProcessLocalProbe::new(config, vec![]);
        let err = plugin
            .check_config(&probe)
            .expect_err("with_iam_hub_redis must fail without RedisPlugin")
            .to_string();
        assert!(err.contains("RedisPlugin"), "{err}");
    }
}
