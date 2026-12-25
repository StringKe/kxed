use super::{
    SwitcherAppEntry, SwitcherAppsRequest, SwitcherAppsSnapshot, SwitcherPublishFailure,
    SwitcherPublishReport, apply_switcher_entries, filter_switcher_entries, is_public_https_url,
};
use crate::livecell::fly::FlyAccounts;
use crate::mesh::plugin::MeshHandlerRegistrar;
use crate::mesh::{MeshBroadcastReport, MeshClient, MeshError};
use futures_util::stream::{self, StreamExt as _};
use parking_lot::RwLock;
use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

/// Hub 提供 `AppSwitcher` 候选清单的 Mesh RPC 方法名。
pub const MESH_METHOD_SWITCHER_APPS: &str = "fly.switcher.apps";

/// Hub 向在线 Spoke 推送 `AppSwitcher` 清单热更新的 Mesh Notify 主题名。
pub const MESH_TOPIC_SWITCHER_UPDATED: &str = "fly.switcher.updated";

const PUSH_TIMEOUT: Duration = Duration::from_secs(3);
const PUSH_FANOUT_CONCURRENCY: usize = 16;
const INITIAL_BACKOFF_MS: &[u64] = &[200, 500, 1_000, 2_000, 5_000];

/// Hub 侧 `AppSwitcher` 清单发布器：维护权威清单、响应 Spoke 拉取并向在线 Spoke 扇出推送热更新。
pub struct FlySwitcherHub {
    accounts: FlyAccounts,
    mesh: MeshClient,
    strict_production: bool,
    allowed_peers: RwLock<Option<Vec<String>>>,
    entries: RwLock<Vec<SwitcherAppEntry>>,
}

impl FlySwitcherHub {
    pub fn new(accounts: FlyAccounts, mesh: MeshClient, strict_production: bool) -> Self {
        Self {
            accounts,
            mesh,
            strict_production,
            allowed_peers: RwLock::new(None),
            entries: RwLock::new(Vec::new()),
        }
    }

    /// 限定允许拉取与接收推送的 Spoke peer 白名单（空列表 fail-closed 拒绝全部对端）。
    #[must_use]
    pub fn with_allowed_peers<I, S>(self, peers: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        *self.allowed_peers.write() = Some(peers.into_iter().map(Into::into).collect());
        self
    }

    /// 读取当前已发布的权威切换器快照。
    pub fn snapshot(&self) -> SwitcherAppsSnapshot {
        SwitcherAppsSnapshot {
            entries: self.entries.read().clone(),
        }
    }

    /// 自动从 `AppState` 查找 `MeshHandlerRegistrar` 并注册 `fly.switcher.apps` 拉取处理器。
    pub fn register_on_app_state(self: &Arc<Self>, state: &kxed_core::plugin::AppState) -> bool {
        let Some(registrar) = state.get::<MeshHandlerRegistrar>() else {
            return false;
        };
        self.install_mesh_handlers(&registrar);
        true
    }

    pub(crate) fn install_mesh_handlers(self: &Arc<Self>, registrar: &MeshHandlerRegistrar) {
        if let Some(allowed) = self.allowed_peers.read().clone() {
            registrar.set_allowed_peers(MESH_METHOD_SWITCHER_APPS, allowed);
        }
        let hub = Arc::clone(self);
        registrar.register_call(
            MESH_METHOD_SWITCHER_APPS,
            move |caller, _req: SwitcherAppsRequest| {
                let hub = Arc::clone(&hub);
                async move {
                    if caller.peer_slug.trim().is_empty() {
                        return Err(kxed_core::AppErr::forbidden().with_code("mesh_peer_forbidden"));
                    }
                    Ok(hub.snapshot())
                }
            },
        );
    }

    /// 刷新权威切换器清单：按 `strict_production` 过滤后更新本地 `FlyAccounts` 并向在线 Spoke 全部健康副本并发扇出推送。
    pub async fn publish_entries(&self, entries: Vec<SwitcherAppEntry>) -> SwitcherPublishReport {
        let filtered = filter_switcher_entries(entries, self.strict_production);
        *self.entries.write() = filtered.clone();
        apply_switcher_entries(&self.accounts, filtered.clone(), self.strict_production);

        let snapshot = SwitcherAppsSnapshot { entries: filtered };
        let allowed_set: Option<BTreeSet<String>> = self
            .allowed_peers
            .read()
            .as_ref()
            .map(|list| list.iter().map(|s| s.trim().to_owned()).collect());
        let local_slug = self.mesh.local_slug();
        let mut target_slugs = BTreeSet::new();
        for peer in self.mesh.peers() {
            if peer.draining {
                continue;
            }
            if local_slug == Some(peer.slug.as_str()) {
                continue;
            }
            if let Some(ref allowed) = allowed_set {
                if !allowed.contains(peer.slug.as_str()) {
                    continue;
                }
            }
            target_slugs.insert(peer.slug);
        }
        if target_slugs.is_empty() {
            return SwitcherPublishReport::default();
        }

        let outcomes: Vec<(String, Result<MeshBroadcastReport, MeshError>)> =
            stream::iter(target_slugs)
                .map(|slug| {
                    let mesh = self.mesh.clone();
                    let snapshot = &snapshot;
                    async move {
                        let res = mesh
                            .peer(&slug)
                            .timeout(PUSH_TIMEOUT)
                            .broadcast_all(MESH_TOPIC_SWITCHER_UPDATED, snapshot)
                            .await;
                        (slug, res)
                    }
                })
                .buffer_unordered(PUSH_FANOUT_CONCURRENCY)
                .collect()
                .await;

        let mut report = SwitcherPublishReport::default();
        for (slug, res) in outcomes {
            match res {
                Ok(peer_report) => {
                    report.total_instances += peer_report.total;
                    report.delivered_instances += peer_report.delivered;
                    report.skipped_draining += peer_report.skipped_draining;
                    if peer_report.delivered > 0 {
                        report.delivered_peers += 1;
                    }
                    for failure in peer_report.failed {
                        tracing::warn!(
                            target: "kxed::livecell::fly",
                            peer = %slug,
                            instance = %failure.instance_id,
                            error = %failure.error,
                            "failed to push app switcher snapshot to spoke instance"
                        );
                        report.failed.push(SwitcherPublishFailure {
                            peer: slug.clone(),
                            instance_id: Some(failure.instance_id),
                            error: failure.error.to_string(),
                        });
                    }
                }
                Err(MeshError::PeerDraining { .. }) => {
                    tracing::debug!(
                        target: "kxed::livecell::fly",
                        peer = %slug,
                        "skipped app switcher snapshot push for draining spoke"
                    );
                }
                Err(err) => {
                    tracing::warn!(
                        target: "kxed::livecell::fly",
                        peer = %slug,
                        error = %err,
                        "failed to push app switcher snapshot to spoke"
                    );
                    report.failed.push(SwitcherPublishFailure {
                        peer: slug,
                        instance_id: None,
                        error: err.to_string(),
                    });
                }
            }
        }
        report.failed.sort_by(|a, b| {
            a.peer
                .cmp(&b.peer)
                .then_with(|| a.instance_id.cmp(&b.instance_id))
        });
        report
    }
}

/// Spoke 侧 `AppSwitcher` 清单同步器：启动退避拉取、周期对账、并通过方法级 Peer ACL 仅接受 Hub 推送热更新。
pub struct FlySwitcherSpoke {
    accounts: FlyAccounts,
    hub_peer: String,
    strict_production: bool,
}

impl FlySwitcherSpoke {
    pub fn new(
        accounts: FlyAccounts,
        hub_peer: impl Into<String>,
        strict_production: bool,
    ) -> Self {
        if strict_production {
            // 严格生产模式启动时即清除任何回环或非公网 HTTPS 静态回退条目。
            let safe: Vec<_> = accounts
                .registered_apps()
                .into_iter()
                .filter(|app| is_public_https_url(app.url()))
                .collect();
            accounts.set_registered_apps(safe);
        }
        Self {
            accounts,
            hub_peer: hub_peer.into(),
            strict_production,
        }
    }

    /// 自动从 `AppState` 查找 `MeshHandlerRegistrar` 并注册 `fly.switcher.updated` 推送处理器（仅允许 `hub_peer`）。
    pub fn register_on_app_state(self: &Arc<Self>, state: &kxed_core::plugin::AppState) -> bool {
        let Some(registrar) = state.get::<MeshHandlerRegistrar>() else {
            return false;
        };
        self.install_mesh_handlers(&registrar);
        true
    }

    pub(crate) fn install_mesh_handlers(self: &Arc<Self>, registrar: &MeshHandlerRegistrar) {
        let spoke = Arc::clone(self);
        registrar.register_notify_with_peers(
            MESH_TOPIC_SWITCHER_UPDATED,
            [self.hub_peer.clone()],
            move |_caller, snapshot: SwitcherAppsSnapshot| {
                let spoke = Arc::clone(&spoke);
                async move {
                    apply_switcher_entries(
                        &spoke.accounts,
                        snapshot.entries,
                        spoke.strict_production,
                    );
                    Ok(())
                }
            },
        );
    }

    /// 主动向 Hub 拉取一次最新切换器清单并应用到本地 `FlyAccounts`。
    pub async fn pull_once(&self, mesh: &MeshClient) -> Result<usize, MeshError> {
        let snapshot: SwitcherAppsSnapshot = mesh
            .peer(&self.hub_peer)
            .call(MESH_METHOD_SWITCHER_APPS, &SwitcherAppsRequest {})
            .await?;
        Ok(apply_switcher_entries(
            &self.accounts,
            snapshot.entries,
            self.strict_production,
        ))
    }

    /// 启动后台拉取与周期对账任务（指数退避首拉 + 固定间隔对账，响应 `stop` 优雅退出）。
    pub fn spawn_sync_task(
        self: Arc<Self>,
        mesh: MeshClient,
        stop: CancellationToken,
        reconcile_interval: Duration,
    ) -> tokio::task::JoinHandle<()> {
        let interval = reconcile_interval.max(Duration::from_secs(5));
        tokio::spawn(async move {
            let mut attempt = 0usize;
            loop {
                if stop.is_cancelled() {
                    return;
                }
                match self.pull_once(&mesh).await {
                    Ok(_) => break,
                    Err(err) => {
                        let delay_ms = INITIAL_BACKOFF_MS
                            .get(attempt)
                            .copied()
                            .unwrap_or(*INITIAL_BACKOFF_MS.last().unwrap_or(&5_000));
                        attempt = attempt.saturating_add(1);
                        tracing::debug!(
                            target: "kxed::livecell::fly",
                            hub = %self.hub_peer,
                            error = %err,
                            delay_ms,
                            "initial app switcher pull from hub failed, retrying"
                        );
                        tokio::select! {
                            () = stop.cancelled() => return,
                            () = tokio::time::sleep(Duration::from_millis(delay_ms)) => {}
                        }
                    }
                }
            }
            loop {
                tokio::select! {
                    () = stop.cancelled() => return,
                    () = tokio::time::sleep(interval) => {
                        if let Err(err) = self.pull_once(&mesh).await {
                            tracing::debug!(
                                target: "kxed::livecell::fly",
                                hub = %self.hub_peer,
                                error = %err,
                                "periodic app switcher reconcile failed"
                            );
                        }
                    }
                }
            }
        })
    }
}
