use crate::auth::AuthConfig;
use crate::livecell::fly::sso::FlySsoConfig;
use crate::livecell::fly::sso_revocation::SsoRevocationMode;
use crate::livecell::fly::sso_stateless::StatelessSsoRuntime;
use kxed_core::plugin::{PluginError, PluginResult, PluginRun};
use std::sync::Arc;

pub(super) fn wire_mesh_sso_revocation(
    context: &PluginRun,
    auth_cfg: &AuthConfig,
    sso: &FlySsoConfig,
    is_stateless_spoke: bool,
    runtime: &Arc<StatelessSsoRuntime>,
) -> PluginResult {
    if sso.revocation.mode == SsoRevocationMode::Off {
        return Ok(());
    }
    #[cfg(feature = "mesh")]
    {
        use crate::livecell::fly::sso_stateless::mesh_revocation::wire::{
            HubRevocationBroadcaster, build_spoke_hook, build_spoke_session_ender, register_hub_rpc,
        };
        use crate::mesh::client::MeshRuntime;
        use crate::mesh::plugin::MeshHandlerRegistrar;

        let state = context.app_state();
        let mesh_rt = state.get::<MeshRuntime>();
        let registrar = state.get::<MeshHandlerRegistrar>();
        let is_hub = sso.login_url.is_none() && !is_stateless_spoke;

        if is_hub {
            if let (Some(mesh_rt), Some(registrar)) = (mesh_rt, registrar) {
                register_hub_rpc(&registrar, Arc::downgrade(runtime));
                runtime.install_hub_broadcaster(HubRevocationBroadcaster::new(
                    mesh_rt,
                    kxed_core::AppCtx::new(state),
                ));
            } else if sso.revocation.mode == SsoRevocationMode::Mesh {
                return Err(PluginError::config(
                    "fly.accounts.sso.revocation.mode = 'mesh' requires MeshPlugin on Hub",
                ));
            }
            return Ok(());
        }

        if let Some(mesh_rt) = mesh_rt {
            let hub_peer = sso
                .revocation
                .hub_peer
                .clone()
                .or_else(|| auth_cfg.sync.hub_peer.clone())
                .unwrap_or_else(|| "hub".to_owned());
            runtime.install_hub_session_ender(build_spoke_session_ender(
                Arc::clone(&mesh_rt),
                kxed_core::AppCtx::new(state.clone()),
                hub_peer.clone(),
                &sso.revocation,
            ));
            let hook = build_spoke_hook(
                mesh_rt,
                kxed_core::AppCtx::new(state),
                hub_peer,
                &sso.revocation,
                registrar.as_deref(),
                Arc::downgrade(runtime),
            );
            runtime.install_mesh_revocation_check(hook);
        } else if sso.revocation.mode == SsoRevocationMode::Mesh {
            return Err(PluginError::config(
                "fly.accounts.sso.revocation.mode = 'mesh' requires MeshPlugin on Spoke",
            ));
        } else {
            tracing::warn!(
                target: "kxed::livecell::sso",
                "stateless SSO spoke started without MeshPlugin; remote revocation checks are inactive"
            );
        }
        Ok(())
    }
    #[cfg(not(feature = "mesh"))]
    {
        let _ = (context, auth_cfg, is_stateless_spoke, runtime);
        if sso.revocation.mode == SsoRevocationMode::Mesh {
            return Err(PluginError::config(
                "fly.accounts.sso.revocation.mode = 'mesh' requires the `mesh` feature",
            ));
        }
        Ok(())
    }
}
