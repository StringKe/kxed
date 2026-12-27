//! `Panel::cluster(...)` 二级模块聚合：将一组关联页面、资源与仪表盘收拢到同一个业务 Cluster，
//! 自动统一路由前缀、权限门禁，并在 Cluster 内所有页面共享渲染 `SubNavigation`。

use super::access::record_decision_timeout;
use super::{IntoLabel, Label, Panel, Shared, Visibility, routes};
use crate::fly::dashboard::DashboardContract;
use crate::fly::frontend::FrontendPage;
use crate::fly::pages::PageContract;
use crate::fly::{ResourceContract, ResourceRoutes};
use crate::sdui::panel::{NavigationActive, NavigationItem, SubNavigation, SubNavigationPosition};
use crate::sdui::{IntoIcon, Language, LiveComponent, Viewer};
use std::future::Future;
use std::sync::Arc;
use tokio::time::{Instant, timeout_at};

type ClusterAction = Box<dyn FnOnce(Panel) -> Panel>;

/// Cluster 内的一个可导航子项（用于渲染共享 `SubNavigation`）。
#[derive(Clone)]
pub(super) struct ClusterNavItem {
    pub path: String,
    pub label: Label,
    pub visible: Option<Visibility>,
}

/// 已注册到 `Panel` 的 Cluster 元数据。
pub(super) struct ClusterMeta {
    pub label: Label,
    pub position: SubNavigationPosition,
    pub gate: Option<Visibility>,
    pub items: Vec<ClusterNavItem>,
}

/// 声明式业务 Cluster 构建器。
pub struct Cluster {
    prefix: String,
    label: Label,
    position: SubNavigationPosition,
    gate: Option<ClusterGate>,
    actions: Vec<ClusterAction>,
}

type ClusterGate = Arc<
    dyn Fn(Viewer) -> crate::sdui::ComponentFuture<'static, Result<bool, String>> + Send + Sync,
>;

impl Cluster {
    pub fn new(prefix: impl Into<String>, label: impl IntoLabel) -> Self {
        Self {
            prefix: prefix.into(),
            label: label.into_label(),
            position: SubNavigationPosition::Top,
            gate: None,
            actions: Vec::new(),
        }
    }

    pub fn icon(mut self, icon: impl IntoIcon) -> Self {
        self.label.icon = Some(icon.into_icon());
        self
    }

    /// 配置共享 `SubNavigation` 的摆放位置（顶栏横排或左侧子侧栏）。
    pub fn sub_navigation_position(mut self, position: SubNavigationPosition) -> Self {
        self.position = position;
        self
    }

    /// 统一权限门禁：同时控制侧栏入口可见性与 Cluster 下所有子路由的访问准入。
    pub fn authorize<A, Fut>(mut self, authorize: A) -> Self
    where
        A: Fn(Viewer) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<bool, String>> + Send + 'static,
    {
        self.gate = Some(Arc::new(move |viewer| Box::pin(authorize(viewer))));
        self
    }

    pub fn page<C, F>(mut self, path: impl AsRef<str>, label: impl IntoLabel, factory: F) -> Self
    where
        C: LiveComponent,
        F: Fn() -> C + Send + Sync + 'static,
    {
        let path = path.as_ref().to_owned();
        let label = label.into_label();
        self.actions
            .push(Box::new(move |panel| panel.page(path, label, factory)));
        self
    }

    pub fn authorized_page<C, F, A, Fut>(
        mut self,
        path: impl AsRef<str>,
        label: impl IntoLabel,
        factory: F,
        authorize: A,
    ) -> Self
    where
        C: LiveComponent,
        F: Fn() -> C + Send + Sync + 'static,
        A: Fn(Viewer) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<bool, String>> + Send + 'static,
    {
        let path = path.as_ref().to_owned();
        let label = label.into_label();
        self.actions.push(Box::new(move |panel| {
            panel.authorized_page(path, label, factory, authorize)
        }));
        self
    }

    pub fn hidden_page<C, F>(mut self, path: impl AsRef<str>, factory: F) -> Self
    where
        C: LiveComponent,
        F: Fn() -> C + Send + Sync + 'static,
    {
        let path = path.as_ref().to_owned();
        self.actions
            .push(Box::new(move |panel| panel.hidden_page(path, factory)));
        self
    }

    pub fn resource<R>(mut self, resource: R) -> Self
    where
        R: ResourceContract + Clone,
    {
        self.actions
            .push(Box::new(move |panel| panel.resource(resource)));
        self
    }

    pub fn dashboard<D, F>(mut self, path: impl AsRef<str>, factory: F) -> Self
    where
        D: DashboardContract,
        F: Fn() -> D + Send + Sync + 'static,
    {
        let path = path.as_ref().to_owned();
        self.actions
            .push(Box::new(move |panel| panel.dashboard(path, factory)));
        self
    }

    /// 按 [`PageContract::route`] 在本 Cluster 下注册自定义 Fly 页面。
    pub fn fly_page<P, F>(mut self, factory: F) -> Self
    where
        P: PageContract,
        F: Fn() -> P + Send + Sync + 'static,
    {
        self.actions
            .push(Box::new(move |panel| panel.fly_page(factory)));
        self
    }

    /// 在本 Cluster 下以显式相对路径注册 [`PageContract`]。
    pub fn fly_page_at<P, F>(mut self, path: impl AsRef<str>, factory: F) -> Self
    where
        P: PageContract,
        F: Fn() -> P + Send + Sync + 'static,
    {
        let path = path.as_ref().to_owned();
        self.actions
            .push(Box::new(move |panel| panel.fly_page_at(path, factory)));
        self
    }

    /// 按 [`FrontendPage::route`] 在本 Cluster 下注册自定义前端页面。
    pub fn frontend_page<P, F>(mut self, factory: F) -> Self
    where
        P: FrontendPage,
        F: Fn() -> P + Send + Sync + 'static,
    {
        self.actions
            .push(Box::new(move |panel| panel.frontend_page(factory)));
        self
    }

    /// 在本 Cluster 下以显式相对路径注册 [`FrontendPage`]。
    pub fn frontend_page_at<P, F>(mut self, path: impl AsRef<str>, factory: F) -> Self
    where
        P: FrontendPage,
        F: Fn() -> P + Send + Sync + 'static,
    {
        let path = path.as_ref().to_string();
        self.actions
            .push(Box::new(move |panel| panel.frontend_page_at(path, factory)));
        self
    }

    /// 为刚加入本 Cluster 的页面或资源开启事件拒权清空，语义同 [`Panel::clear_on_forbidden_event`]。
    pub fn clear_on_forbidden_event(mut self) -> Self {
        self.actions.push(Box::new(Panel::clear_on_forbidden_event));
        self
    }
}

impl Panel {
    /// 注册一个业务 Cluster：统一前缀、权限门禁与共享 `SubNavigation`。
    pub fn cluster(mut self, cluster: Cluster) -> Self {
        let prefix = routes::join(&self.base, &cluster.prefix);
        let panel_id = self.shared.id.clone();
        let gate: Option<Visibility> = cluster.gate.map(|gate| {
            let entry_path = prefix.clone();
            let visible: Visibility = Arc::new(move |viewer, limit| {
                let (panel_id, entry_path, gate) =
                    (panel_id.clone(), entry_path.clone(), gate.clone());
                let deadline = Instant::now() + limit;
                Box::pin(async move {
                    let Ok(decision) = timeout_at(deadline, gate(viewer)).await else {
                        record_decision_timeout(&panel_id, &entry_path, limit);
                        return Ok(false);
                    };
                    decision
                })
            });
            visible
        });

        let cluster_idx = self.shared.clusters.len();
        self.shared.clusters.push(ClusterMeta {
            label: cluster.label.clone(),
            position: cluster.position,
            gate: gate.clone(),
            items: Vec::new(),
        });

        let start = self.shared.entries.len();
        let prev_base = std::mem::replace(&mut self.base, prefix.clone());
        let mut panel = self;
        for action in cluster.actions {
            panel = action(panel);
        }
        panel.base = prev_base;

        let mut nav_items = Vec::new();
        let mut root_assigned = false;
        for entry in &mut panel.shared.entries[start..] {
            entry.cluster = Some(cluster_idx);
            if let Some(child_label) = entry.label.take() {
                nav_items.push(ClusterNavItem {
                    path: entry.path.clone(),
                    label: child_label,
                    visible: entry.visible.clone(),
                });
                if !root_assigned {
                    entry.label = Some(cluster.label.clone());
                    entry.visible = gate.clone();
                    entry.cluster_root = Some(prefix.clone());
                    root_assigned = true;
                } else {
                    entry.visible = None;
                }
            }
        }
        panel.shared.clusters[cluster_idx].items = nav_items;
        panel.last_entry_start = (start < panel.shared.entries.len()).then_some(start);
        panel
    }

    /// 内联闭包写法注册业务 Cluster。
    pub fn cluster_with(
        self,
        prefix: impl Into<String>,
        label: impl IntoLabel,
        build: impl FnOnce(Cluster) -> Cluster,
    ) -> Self {
        self.cluster(build(Cluster::new(prefix, label)))
    }
}

/// 校验 Cluster 级权限门禁；没有配置门禁时直接放行。
pub(super) async fn allows(
    shared: &Shared,
    cluster_idx: usize,
    viewer: &Viewer,
) -> Result<bool, String> {
    let Some(gate) = shared
        .clusters
        .get(cluster_idx)
        .and_then(|meta| meta.gate.as_ref())
    else {
        return Ok(true);
    };
    gate(viewer.clone(), shared.deadlines.navigation).await
}

/// 为当前 Cluster 页面构建已按权限裁剪的共享 `SubNavigation`。
pub(super) async fn build_subnav<'a>(
    shared: &Shared,
    cluster_idx: usize,
    current_path: &str,
    language: &Language,
    viewer: &Viewer,
    param: impl Fn(&str) -> Option<&'a str>,
) -> Result<SubNavigation, String> {
    let Some(meta) = shared.clusters.get(cluster_idx) else {
        return Ok(SubNavigation::make(current_path));
    };
    let bound_items: Vec<_> = meta
        .items
        .iter()
        .filter_map(|item| {
            let bound = ResourceRoutes::new(&item.path).bind_with(&param)?;
            Some((item, bound.index()))
        })
        .collect();
    let limit = shared.deadlines.navigation;
    let decisions = crate::fly::authorize_bounded(bound_items.iter().map(|(item, _)| {
        let visible = item.visible.clone();
        let viewer = viewer.clone();
        async move {
            match visible {
                Some(check) => check(viewer, limit).await,
                None => Ok(true),
            }
        }
    }))
    .await?;
    let paths: Vec<_> = bound_items.iter().map(|(_, path)| path.clone()).collect();
    let items: Vec<_> = bound_items
        .into_iter()
        .zip(decisions)
        .filter_map(|((item, path), allowed)| {
            if !allowed {
                return None;
            }
            // 首个页签常挂在 Cluster 根地址上，是其余页签地址的前缀：命中更深的页签时让给它。
            let under = |current: &str, url: &str| NavigationActive::Prefix.matches(current, url);
            let mut deeper = paths.clone();
            deeper.retain(|other| *other != path && under(other, &path));
            let own = path.clone();
            let mut nav =
                NavigationItem::make(item.label.text(language), path).active_with(move |current| {
                    under(current, &own) && !deeper.iter().any(|other| under(current, other))
                });
            if let Some(icon) = &item.label.icon {
                nav = nav.icon(icon.clone());
            }
            Some(nav)
        })
        .collect();
    Ok(SubNavigation::make(current_path)
        .label(meta.label.text(language))
        .position(meta.position)
        .items(items))
}
