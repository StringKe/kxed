//! 导入页与导入结果页是 host 的原生 HTTP 页面（表单要带 session CSRF 令牌，Livecell 页面拿不到它），外壳在这里静态渲染：准入与侧栏导航同一次裁决，没有 Livecell 连接，因此不带全局搜索、通知中心与断线提示；
//! host 交来的 `head` 加载主题脚本、runtime 与 Alpine，账户菜单、侧栏折叠与配色切换照常可用。

use super::page::{viewer_apps, viewer_profile, Shell};
use super::resource::tenant_admits;
use super::{navigation, AppLink, Shared};
use crate::sdui::{
    Breadcrumb, ComponentFuture, HeadTag, Html, Language, RenderCtx, RenderOperation,
    ResolvedNavigation, Viewer, ViewerProfile,
};
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::Arc;

/// Panel 交给导入页的入口：`Ok(None)` 是拒绝，`Err` 是暂时不可用。
pub(crate) type PanelFramer = Arc<
    dyn Fn(FrameVisit) -> ComponentFuture<'static, Result<Option<PanelFrame>, String>>
        + Send
        + Sync,
>;

/// 一次访问的事实：`list` 是绑定后的所属列表地址，导航按它激活；`return_to` 是本页地址，账户菜单据此返回。
pub(crate) struct FrameVisit {
    pub viewer: Viewer,
    pub list: String,
    pub params: BTreeMap<String, String>,
    pub language: Language,
    pub return_to: String,
}

pub(crate) struct PanelFrame {
    shared: Arc<Shared>,
    viewer: Viewer,
    navigation: ResolvedNavigation,
    profile: ViewerProfile,
    apps: Vec<AppLink>,
    return_to: String,
    api_tokens_url: Option<String>,
    head: Arc<[HeadTag]>,
}

pub(super) fn framer(shared: Arc<Shared>) -> PanelFramer {
    Arc::new(move |visit: FrameVisit| {
        let shared = shared.clone();
        Box::pin(async move {
            let param = |name: &str| visit.params.get(name).map(String::as_str);
            if !tenant_admits(&shared, &visit.viewer, param) {
                return Ok(None);
            }
            let entries = navigation::bind_with(&shared, &visit.language, param);
            let Some(navigation) =
                navigation::authorize(&shared, &entries, &visit.viewer, &visit.list).await?
            else {
                return Ok(None);
            };
            let profile = viewer_profile(&shared, &visit.viewer).await;
            let apps = viewer_apps(&shared, &visit.viewer).await;
            let api_tokens_url = shared
                .api_tokens
                .as_ref()
                .and_then(|config| config.bound_url(param));
            Ok(Some(PanelFrame {
                shared,
                viewer: visit.viewer,
                navigation,
                profile,
                apps,
                return_to: visit.return_to,
                api_tokens_url,
                head: Arc::from([]),
            }))
        })
    })
}

impl PanelFrame {
    pub(crate) fn with_head(mut self, head: Arc<[HeadTag]>) -> Self {
        self.head = head;
        self
    }

    pub(crate) fn head(&self) -> &[HeadTag] {
        &self.head
    }

    /// 面包屑是所属列表加本页标题，标题同时是页头。
    pub(crate) fn render(&self, language: &Language, heading: &str, content: Html) -> Html {
        let state = Value::Null;
        let base = RenderCtx::new("kxed-fly-transfer", 0)
            .with_locale(language.locale(), language.catalog());
        let ctx = base.with_schema(&state, &self.viewer, RenderOperation::Direct);
        let ctx = ctx.with_viewer_profile(&self.profile);
        let timezone = super::ViewerTimezone::new(self.shared.defaults.current_timezone())
            .unwrap_or_else(|_| super::ViewerTimezone::utc());
        Shell {
            shared: &self.shared,
            navigation: &self.navigation,
            sub_navigation: None,
            profile: &self.profile,
            apps: &self.apps,
            timezone: &timezone,
            return_to: &self.return_to,
            api_tokens_url: self.api_tokens_url.as_deref(),
            breadcrumb: Breadcrumb::from_navigation(&self.navigation).text(heading.to_owned()),
            heading: Some(heading.to_owned()),
            tab_title: None,
            tracked: true,
            live: None,
        }
        .render(&ctx, content)
    }
}
