use super::AuthPlugin;
use super::authz_setup::AuthReadinessGate;
use crate::auth::AuthConfig;
use crate::auth::sync::{AuthSyncMode, AuthSyncSpoke};
use kxed_core::plugin::{PluginResult, PluginRun};
use std::sync::Arc;

/// 周期对账或清单注册连续失败到该次数时升级为 warn，恢复时记一条 info。
const RECONCILE_WARN_AFTER: u32 = 2;

impl AuthPlugin {
    pub(super) fn spawn_sync_reconcile(
        ctx: &PluginRun,
        config: &AuthConfig,
        gate: Arc<AuthReadinessGate>,
    ) -> PluginResult {
        if config.sync.mode != AuthSyncMode::Spoke {
            return Ok(());
        }
        let Some(spoke) = ctx.app_state().get::<AuthSyncSpoke>() else {
            return Ok(());
        };
        let require_manifest = config.sync.require_manifest_registered;
        if !spoke.has_mesh() && !require_manifest {
            return Ok(());
        }
        let spoke = Arc::clone(&spoke);
        let stop = ctx.stop_token();
        let health = ctx.health();
        let activation = ctx.activation();
        let interval_secs = config.sync.reconcile_interval_secs.max(1);
        ctx.spawn("auth-sync-reconcile", async move {
            let activated = tokio::select! {
                biased;
                _ = stop.cancelled() => return Ok(()),
                ok = activation.is_activated() => ok,
            };
            if !activated {
                return Ok(());
            }
            if require_manifest && !spoke.is_manifest_registered() {
                gate.set_manifest_ready(false, &health);
            }
            let mut sync_failures: u32 = 0;
            let mut manifest_failures: u32 = 0;
            let mut ticker = tokio::time::interval(std::time::Duration::from_secs(interval_secs));
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                tokio::select! {
                    biased;
                    _ = stop.cancelled() => return Ok(()),
                    _ = ticker.tick() => {}
                }
                if !spoke.has_mesh() {
                    if require_manifest {
                        gate.set_manifest_ready(spoke.is_manifest_registered(), &health);
                    }
                    continue;
                }
                if !spoke.is_manifest_registered() {
                    if require_manifest {
                        gate.set_manifest_ready(false, &health);
                    }
                    match spoke.ensure_manifest_registered_via_mesh().await {
                        Ok(Some(ack)) => {
                            if manifest_failures >= RECONCILE_WARN_AFTER {
                                tracing::info!(
                                    target: "kxed::auth::sync",
                                    app_slug = %spoke.manifest().app_slug,
                                    failures = manifest_failures,
                                    revision = ack.revision,
                                    "spoke manifest registration recovered"
                                );
                            }
                            manifest_failures = 0;
                            if require_manifest {
                                gate.set_manifest_ready(spoke.is_manifest_registered(), &health);
                            }
                        }
                        Ok(None) => {
                            manifest_failures = 0;
                            if require_manifest {
                                gate.set_manifest_ready(spoke.is_manifest_registered(), &health);
                            }
                        }
                        Err(err) => {
                            manifest_failures = manifest_failures.saturating_add(1);
                            if manifest_failures == RECONCILE_WARN_AFTER {
                                tracing::warn!(
                                    target: "kxed::auth::sync",
                                    app_slug = %spoke.manifest().app_slug,
                                    error = %err,
                                    failures = manifest_failures,
                                    "spoke manifest registration keeps failing"
                                );
                            } else {
                                tracing::debug!(
                                    target: "kxed::auth::sync",
                                    app_slug = %spoke.manifest().app_slug,
                                    error = %err,
                                    failures = manifest_failures,
                                    "spoke manifest registration pending hub availability"
                                );
                            }
                        }
                    }
                }
                match spoke.sync_once_via_mesh().await {
                    Ok(_) if sync_failures >= RECONCILE_WARN_AFTER => {
                        tracing::info!(
                            target: "kxed::auth::sync",
                            failures = sync_failures,
                            "spoke authz reconciliation recovered"
                        );
                        sync_failures = 0;
                    }
                    Ok(_) => sync_failures = 0,
                    Err(err) => {
                        sync_failures = sync_failures.saturating_add(1);
                        // 启动时 Hub 可能还没连上，第一次失败不算异常；连续失败说明本地授权数据在变旧，要让线上看得见。
                        if sync_failures == RECONCILE_WARN_AFTER {
                            tracing::warn!(
                                target: "kxed::auth::sync",
                                error = %err,
                                failures = sync_failures,
                                "spoke authz reconciliation keeps failing; local grants may be stale"
                            );
                        } else {
                            tracing::debug!(
                                target: "kxed::auth::sync",
                                error = %err,
                                failures = sync_failures,
                                "spoke periodic authz reconciliation failed"
                            );
                        }
                    }
                }
                if require_manifest {
                    gate.set_manifest_ready(spoke.is_manifest_registered(), &health);
                }
            }
        })
    }
}
