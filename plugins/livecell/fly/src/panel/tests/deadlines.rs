//! 导航裁决与仪表盘一轮取数的期限：卡住的权限服务与业务库按 Panel 的期限结束，页面不以 mount 超时结束。
//! 期限在 register 时按 runtime 的 `command_timeout` 收紧；暂停的时钟在运行时空闲时直接拨到期限。

use super::{Access, Counter};
use crate::dashboard::tests::settled;
use crate::dashboard::{DashboardContract, DashboardWidget, DashboardWidgets, WidgetData};
use crate::panel::{Panel, PanelAccess};
use crate::{ResourceAccess, ResourceContract, ResourceError, ResourceRoutes};
use kxed_livecell_sdui::{
    LiveErrorKind, LivecellLimits, LivecellRuntime, MountError, PageLanguage, Schema, StatWidget,
    Viewer,
};
use serde_json::Value;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

/// 权限查询在 `delay` 之后放行全部操作；`None` 表示一直不返回。
#[derive(Clone)]
struct Delayed(Option<Duration>);

impl ResourceContract for Delayed {
    type Record = Value;
    type Id = u64;

    fn routes() -> ResourceRoutes {
        ResourceRoutes::new("/stalled")
    }

    fn label() -> String {
        "Stalled".to_string()
    }

    fn form() -> Schema {
        Schema::new()
    }

    async fn access(
        &self,
        _viewer: &Viewer,
        _id: Option<&u64>,
    ) -> Result<ResourceAccess, ResourceError> {
        match self.0 {
            Some(delay) => tokio::time::sleep(delay).await,
            None => std::future::pending().await,
        }
        Ok(ResourceAccess::all())
    }

    async fn find(&self, _viewer: &Viewer, _id: &u64) -> Result<Value, ResourceError> {
        Err(ResourceError::not_found("Stalled record not found"))
    }

    async fn create(&self, _viewer: &Viewer, _data: &Value) -> Result<u64, ResourceError> {
        Ok(1)
    }

    async fn update(
        &self,
        _viewer: &Viewer,
        _id: &u64,
        _data: &Value,
    ) -> Result<(), ResourceError> {
        Ok(())
    }

    async fn delete(&self, _viewer: &Viewer, _id: &u64) -> Result<(), ResourceError> {
        Ok(())
    }
}

fn workbench() -> Counter {
    Counter {
        calls: Arc::default(),
        drops: Arc::default(),
    }
}

fn open() -> Arc<Access> {
    Arc::new(Access(AtomicBool::new(true)))
}

/// 一个 Resource 的可见性裁决到期只隐藏这一条，其余条目与当前页照常出页。
#[tokio::test(start_paused = true)]
async fn a_stalled_resource_visibility_check_hides_only_its_entry() {
    let runtime = LivecellRuntime::default();
    Panel::new("admin", "/admin", open())
        .page("work", "Workbench", workbench)
        .resource(Delayed(None))
        .register(&runtime)
        .unwrap();
    let page = runtime
        .mount("/admin/work", None, Viewer::authenticated("alice"))
        .await
        .unwrap();
    let html = page.html.__rendered();
    assert!(html.contains("Protected workbench"), "{html}");
    assert!(html.contains("href=\"/admin/work\""), "{html}");
    assert!(!html.contains("href=\"/admin/stalled\""), "{html}");
}

/// 取数一直不返回的卡片。
struct Hung;

impl DashboardWidget for Hung {
    type Data = ();
    type Widget = StatWidget;

    async fn load(&self, _viewer: &Viewer) -> Result<WidgetData<()>, ResourceError> {
        std::future::pending().await
    }

    fn build(&self, _data: Option<&()>) -> StatWidget {
        StatWidget::make().heading("Hung")
    }
}

const HUNG_CARDS: usize = 3;

/// 全部卡片卡住的首页。
struct Stuck;

impl DashboardContract for Stuck {
    fn localized_label(_page: &impl PageLanguage) -> String {
        "Overview".to_string()
    }

    fn widgets(&self) -> DashboardWidgets {
        (0..HUNG_CARDS).fold(DashboardWidgets::new(), |widgets, _| widgets.widget(Hung))
    }
}

fn limited(command_timeout: Duration) -> LivecellRuntime {
    LivecellRuntime::with_limits(LivecellLimits {
        command_timeout,
        ..LivecellLimits::default()
    })
    .unwrap()
}

/// Resource 可见性与全部卡片同时卡住时首页照常出页：Resource 条目隐藏，卡片先显示加载中、到期后显示加载超时，不计 mount 超时。
async fn assert_stuck_home_opens(runtime: LivecellRuntime) {
    Panel::new("admin", "/admin", open())
        .dashboard("/", || Stuck)
        .page("work", "Workbench", workbench)
        .resource(Delayed(None))
        .register(&runtime)
        .unwrap();
    let viewer = Viewer::authenticated("alice");
    let page = runtime.mount("/admin", None, viewer.clone()).await.unwrap();
    let first = page.html.__rendered();
    assert_eq!(
        first.matches("data-state=\"loading\"").count(),
        HUNG_CARDS,
        "{first}"
    );
    let html = settled(&runtime, &page, &viewer).await;
    assert_eq!(
        html.matches("Loading timed out").count(),
        HUNG_CARDS,
        "{html}"
    );
    assert!(html.contains("href=\"/admin/work\""), "{html}");
    assert!(!html.contains("href=\"/admin/stalled\""), "{html}");
    assert_eq!(runtime.metrics_snapshot().mount_timeout_total, 0);
}

#[tokio::test(start_paused = true)]
async fn a_stalled_resource_and_stalled_cards_still_open_the_home_page() {
    assert_stuck_home_opens(LivecellRuntime::default()).await;
}

/// 缺省的 3 秒导航与 10 秒一轮合计超过 4 秒的命令期限，register 按比例收紧后页面仍在期限内出页。
#[tokio::test(start_paused = true)]
async fn a_short_command_timeout_tightens_the_panel_deadlines() {
    assert_stuck_home_opens(limited(Duration::from_secs(4))).await;
}

async fn shows_slow_entry(panel: Panel, runtime: &LivecellRuntime) -> bool {
    panel
        .page("work", "Workbench", workbench)
        .resource(Delayed(Some(Duration::from_secs(2))))
        .register(runtime)
        .unwrap();
    let page = runtime
        .mount("/admin/work", None, Viewer::authenticated("alice"))
        .await
        .unwrap();
    page.html.__rendered().contains("href=\"/admin/stalled\"")
}

/// 两秒才裁决完的 Resource 在缺省期限内照常显示，Panel 把期限覆盖成一秒后按到期隐藏。
#[tokio::test(start_paused = true)]
async fn a_panel_navigation_timeout_overrides_the_default() {
    let runtime = LivecellRuntime::default();
    assert!(shows_slow_entry(Panel::new("admin", "/admin", open()), &runtime).await);
    let runtime = LivecellRuntime::default();
    let panel = Panel::new("admin", "/admin", open()).navigation_timeout(Duration::from_secs(1));
    assert!(!shows_slow_entry(panel, &runtime).await);
}

/// 覆盖值超过 `command_timeout` 的 15% 时按它收紧：10 秒的命令期限下导航至多 1.5 秒，两秒的裁决到期隐藏。
#[tokio::test(start_paused = true)]
async fn a_navigation_timeout_beyond_the_command_budget_is_tightened() {
    let runtime = limited(Duration::from_secs(10));
    let panel = Panel::new("admin", "/admin", open()).navigation_timeout(Duration::from_secs(5));
    assert!(!shows_slow_entry(panel, &runtime).await);
}

/// 批量裁决一直不返回的 Panel 权限服务。
struct Hanging;

impl PanelAccess for Hanging {
    async fn allows(&self, _: &str, _: &Viewer, _: &str) -> Result<bool, String> {
        std::future::pending().await
    }
}

/// 当前页与导航的那一批裁决到期按暂时故障处理：mount 回可重试的 Unavailable，不放行，也不以 mount 超时结束。
#[tokio::test(start_paused = true)]
async fn a_stalled_panel_access_batch_is_a_retryable_unavailable_mount() {
    let runtime = LivecellRuntime::default();
    Panel::new("admin", "/admin", Arc::new(Hanging))
        .page("work", "Workbench", workbench)
        .register(&runtime)
        .unwrap();
    let mounted = runtime
        .mount("/admin/work", None, Viewer::authenticated("alice"))
        .await;
    assert!(
        matches!(
            &mounted,
            Err(MountError::Component(error))
                if error.kind() == LiveErrorKind::Unavailable
                    && error.detail().contains("Panel access decision timed out")
        ),
        "{:?}",
        mounted.err()
    );
    assert_eq!(runtime.metrics_snapshot().mount_timeout_total, 0);
}
