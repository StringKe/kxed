//! Panel 页面上下文辅助：向子页面下发 `PanelDefaults` 与 `ViewerTimezone`，并处理 Cluster 权限门禁与子导航解析。

use super::{PanelPage, ACCESS_DENIED};
use crate::fly::panel::{
    cluster, defaults, not_found, timezone, PanelDefaults, Shared, ViewerTimezone,
};
use crate::sdui::panel::SubNavigation;
use crate::sdui::{
    ComponentBox, ComponentEvent, Language, LiveError, LiveResult, LiveResultExt, MountCtx,
    ResolvedNavigation, Viewer,
};
use std::collections::BTreeMap;
use std::future::Future;

impl PanelPage {
    pub(super) fn denied(&self) -> LiveError {
        LiveError::forbidden(crate::fly::i18n::text(&self.language, ACCESS_DENIED, &[]))
    }

    pub(super) fn tenant_matches(&self, viewer: &Viewer) -> bool {
        self.shared.tenant_parameter.is_none()
            || self
                .tenant
                .as_deref()
                .is_some_and(|tenant| viewer.tenant() == Some(tenant))
    }

    /// 内层页面 mount 报 `NotFound`：外壳、导航与权限结论保留，主体换成面板内的「记录不存在」结果页。
    pub(super) fn show_missing(&mut self, ctx: &MountCtx<'_>, error: &LiveError) {
        let trail = self.navigation.active_trail();
        let missing = not_found::Missing::new(&self.shared, ctx, trail.last().copied(), error);
        self.inner = Some(ComponentBox::new(missing));
        self.missing = true;
    }

    pub(super) async fn clear(&mut self) -> LiveResult {
        self.navigation = ResolvedNavigation::default();
        self.sub_navigation = None;
        self.search = None;
        self.inbox = None;
        self.missing = false;
        let Some(inner) = &mut self.inner else {
            return Ok(());
        };
        let released = inner.drop_component().await;
        self.inner = None;
        released
    }
}

pub(super) async fn scope_async<F, R>(
    defaults_val: PanelDefaults,
    tz_val: ViewerTimezone,
    future: F,
) -> R
where
    F: Future<Output = R>,
{
    defaults::scope_async(defaults_val, timezone::scope_async(tz_val, future)).await
}

pub(super) fn scope_sync<R>(
    defaults_val: &PanelDefaults,
    tz_val: &ViewerTimezone,
    f: impl FnOnce() -> R,
) -> R {
    defaults::scope_sync(defaults_val, || timezone::scope_sync(tz_val, f))
}

pub(super) async fn resolve_timezone(
    shared: &Shared,
    viewer: &Viewer,
    query: Option<&str>,
) -> ViewerTimezone {
    match &shared.timezone_switcher {
        Some(switcher) => switcher.resolve(viewer, query, &shared.defaults).await,
        None => ViewerTimezone::new(shared.defaults.current_timezone())
            .unwrap_or_else(|_| ViewerTimezone::utc()),
    }
}

pub(super) async fn handle_timezone_event(
    shared: &Shared,
    event: &ComponentEvent,
    viewer: &Viewer,
) -> Option<ViewerTimezone> {
    shared
        .timezone_switcher
        .as_ref()?
        .handle_event(event, viewer)
        .await
}

pub(super) async fn check_cluster_gate(
    shared: &Shared,
    cluster_idx: Option<usize>,
    viewer: &Viewer,
) -> LiveResult<bool> {
    let Some(idx) = cluster_idx else {
        return Ok(true);
    };
    cluster::allows(shared, idx, viewer).await.or_unavailable()
}

pub(super) async fn build_cluster_subnav(
    shared: &Shared,
    cluster_idx: Option<usize>,
    path: &str,
    language: &Language,
    viewer: &Viewer,
    params: &BTreeMap<String, String>,
) -> LiveResult<Option<SubNavigation>> {
    let Some(idx) = cluster_idx else {
        return Ok(None);
    };
    let subnav = cluster::build_subnav(shared, idx, path, language, viewer, |name| {
        params.get(name).map(String::as_str)
    })
    .await
    .or_unavailable()?;
    Ok((!subnav.is_empty()).then_some(subnav))
}
