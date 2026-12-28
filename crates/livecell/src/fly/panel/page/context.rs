//! Panel 页面上下文辅助：向子页面下发 `PanelDefaults` 与 `ViewerTimezone`，并处理 Cluster 权限门禁与子导航解析。

use super::{ACCESS_DENIED, PanelPage};
use crate::fly::panel::badges::Badges;
use crate::fly::panel::{
    PanelDefaults, Shared, ViewerTimezone, cluster, defaults, not_found, timezone,
};
use crate::sdui::panel::SubNavigation;
use crate::sdui::{
    ComponentBox, ComponentEvent, EventCtx, Language, LiveError, LiveResult, LiveResultExt,
    MountCtx, ResolvedNavigation, TopicMessage, Viewer,
};
use std::collections::BTreeMap;
use std::future::Future;

impl PanelPage {
    pub(super) fn denied(&self) -> LiveError {
        LiveError::forbidden(crate::fly::i18n::text(&self.language, ACCESS_DENIED, &[]))
    }

    pub(super) fn denied_with_subtitle(&self) -> LiveError {
        match &self.forbidden_subtitle {
            Some(text) if !text.trim().is_empty() => LiveError::forbidden(text.clone()),
            _ => self.denied(),
        }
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

    pub(super) fn warn_denied(&self, viewer: &Viewer, reason: &'static str) {
        tracing::warn!(
            target: "kxed::livecell::access",
            guard = viewer.guard().unwrap_or(""),
            reason,
            panel = self.shared.id.as_str(),
            path = %self.path,
            subject = viewer.subject().unwrap_or(""),
            tenant = viewer.tenant().unwrap_or(""),
            "panel page denied"
        );
    }

    /// 外壳自己的消息：角标的异步取数结果、通知中心与角标订阅的 topic。返回 `true` 时消息已处理完，不再交给内层页面。
    /// 只属于角标的 topic 只记下待取、开合并窗口，不复核也不重绘，复核与取数留到窗口结束；
    /// 与通知中心或内层页面共用的 topic 先复核当前页与导航，被拒时清空并返回 forbidden。
    pub(super) async fn shell_info(
        &mut self,
        message: &TopicMessage,
        ctx: &mut EventCtx<'_>,
    ) -> LiveResult<bool> {
        if let Some(badges) = &mut self.badges
            && badges.loaded(message)
        {
            return Ok(true);
        }
        if message.topic.is_empty() {
            return Ok(false);
        }
        let topic = message.topic.as_str();
        let shared = self.inner_topics.iter().any(|own| own == topic)
            || self
                .inbox
                .as_ref()
                .is_some_and(|inbox| inbox.is_topic(topic));
        if let Some(badges) = self.badges.as_mut().filter(|badges| badges.wants(topic)) {
            badges.signal(topic, ctx);
            if !shared {
                ctx.skip_render();
                return Ok(true);
            }
        }
        let Some(resolved) = self.resolve(ctx.viewer()).await? else {
            self.clear().await?;
            return Err(self.denied());
        };
        self.navigation = resolved;
        if let Some(inbox) = &mut self.inbox
            && inbox.info(message, ctx).await
        {
            return Ok(true);
        }
        Ok(false)
    }

    /// 外壳自己的流：角标的定时重取与合并窗口结束。先释放窗口占位再复核当前页与导航，按复核后的导航取数。
    pub(super) async fn shell_stream(
        &mut self,
        key: &str,
        ctx: &mut EventCtx<'_>,
    ) -> LiveResult<bool> {
        if self.badges.is_none() {
            return Ok(false);
        }
        let is_flush = Badges::is_flush(key);
        let is_poll = Badges::is_poll(key);
        if !is_flush && !is_poll {
            return Ok(false);
        }
        if is_flush && let Some(badges) = &mut self.badges {
            badges.close_window(key);
        }
        let Some(resolved) = self.resolve(ctx.viewer()).await? else {
            self.clear().await?;
            return Err(self.denied());
        };
        self.navigation = resolved;
        let Some(badges) = &mut self.badges else {
            return Ok(false);
        };
        Ok(badges.flush(key, &self.navigation, ctx).await
            || badges.tick(key, &self.navigation, ctx).await)
    }

    pub(super) async fn clear(&mut self) -> LiveResult {
        self.navigation = ResolvedNavigation::default();
        self.sub_navigation = None;
        self.search = None;
        self.inbox = None;
        self.badges = None;
        self.missing = false;
        self.forbidden_subtitle = None;
        let Some(inner) = &mut self.inner else {
            return Ok(());
        };
        let released = inner.drop_component().await;
        self.inner = None;
        released
    }

    /// 仅清空内层页面并记录拒绝文案，保留外层导航、搜索与通知，供内页事件拒权时切换为无权限视图。
    pub(super) async fn clear_inner(&mut self, subtitle: Option<String>) -> LiveResult {
        self.missing = false;
        self.forbidden_subtitle = subtitle;
        let Some(inner) = &mut self.inner else {
            return Ok(());
        };
        let released = inner.drop_component().await;
        self.inner = None;
        released
    }

    pub(super) async fn dispatch_inner_event(
        &mut self,
        event: ComponentEvent,
        ctx: &mut crate::sdui::EventCtx<'_>,
    ) -> LiveResult {
        let Some(inner) = &mut self.inner else {
            return Err(self.denied_with_subtitle());
        };
        let should_clear = self.clear_on_forbidden_event || inner.should_clear_on_forbidden_event();
        let outcome = scope_async(
            self.shared.defaults.clone(),
            self.timezone.clone(),
            inner.event(event, ctx),
        )
        .await;
        if let Err(ref error) = outcome
            && error.kind() == crate::sdui::LiveErrorKind::Forbidden
            && should_clear
        {
            let msg = error.message().trim();
            let subtitle = (!msg.is_empty()).then(|| msg.to_owned());
            if let Err(drop_err) = self.clear_inner(subtitle).await {
                tracing::warn!(
                    target: "kxed::livecell",
                    panel = %self.shared.id,
                    path = %self.path,
                    error = %drop_err,
                    "failed to drop inner page after forbidden event"
                );
            }
            ctx.render_page();
        }
        outcome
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

impl super::PanelPage {
    pub(in crate::fly::panel) fn new(
        shared: std::sync::Arc<Shared>,
        factory: super::Factory,
        crumb: Option<super::Crumb>,
        cluster: Option<usize>,
        catch_all: bool,
        has_inner_page: bool,
        clear_on_forbidden_event: bool,
    ) -> Self {
        Self {
            catch_all,
            has_inner_page,
            clear_on_forbidden_event,
            forbidden_subtitle: None,
            shared,
            factory,
            crumb,
            cluster,
            middle: None,
            inner: None,
            path: String::new(),
            return_to: String::new(),
            tenant: None,
            entries: crate::sdui::Navigation::new(),
            navigation: crate::sdui::ResolvedNavigation::default(),
            sub_navigation: None,
            language: Language::default(),
            brand_name: String::new(),
            profile: crate::sdui::ViewerProfile::default(),
            apps: Vec::new(),
            timezone: ViewerTimezone::utc(),
            search: None,
            inbox: None,
            badges: None,
            inner_topics: Vec::new(),
            api_tokens_url: None,
            missing: false,
            shell_epoch: 0,
            shell_cache: std::sync::Mutex::new(None),
        }
    }

    /// 只借字段：内层 `ComponentBox` 不是 `Sync`，借整个页面的 future 不能跨线程。
    pub(super) fn resolve<'a>(
        &'a self,
        viewer: &'a Viewer,
    ) -> impl std::future::Future<Output = LiveResult<Option<crate::sdui::ResolvedNavigation>>> + Send + 'a
    {
        let allowed = self.tenant_matches(viewer);
        let (shared, entries, path, cluster) =
            (&self.shared, &self.entries, &self.path, self.cluster);
        async move {
            if !allowed || !check_cluster_gate(shared, cluster, viewer).await? {
                return Ok(None);
            }
            super::navigation::authorize(shared, entries, viewer, path)
                .await
                .or_unavailable()
        }
    }

    /// 纯字段更新只校验当前页准入（租户 + Cluster 门禁 + 当前路径），跳过重算整棵侧栏导航。
    pub(super) fn allow_current_page<'a>(
        &'a self,
        viewer: &'a Viewer,
    ) -> impl std::future::Future<Output = LiveResult<bool>> + Send + 'a {
        let allowed = self.tenant_matches(viewer);
        let (shared, path, cluster) = (&self.shared, &self.path, self.cluster);
        async move {
            if !allowed || !check_cluster_gate(shared, cluster, viewer).await? {
                return Ok(false);
            }
            let limit = shared.deadlines.navigation;
            let decision = shared.access.allows(&shared.id, viewer, path);
            let Ok(granted) = tokio::time::timeout(limit, decision).await else {
                crate::fly::panel::access::record_decision_timeout(&shared.id, path, limit);
                return Err(LiveError::unavailable("Panel access decision timed out"));
            };
            granted.or_unavailable()
        }
    }
}
