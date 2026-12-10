use super::{CronAdmin, CronSchedulePageView, CronScheduleView, CronSchedulesResource};
use kxed_core::auth::{
    Authorizer, AuthzDecision, AuthzError, AuthzRequest, BoxFuture, DenyReason, FilterPlan,
    FilterRequest, PrincipalUid,
};
use kxed_livecell::fly::panel::{Panel, PanelAccess};
use kxed_livecell::fly::sdui::{Language, LivecellRuntime, Locale, Viewer};
use kxed_livecell::fly::{ResourceContract, ResourceError};
use kxed_livecell::ComponentFuture;
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

struct AllowAllPanel;

impl PanelAccess for AllowAllPanel {
    async fn allows(&self, _panel: &str, _viewer: &Viewer, _path: &str) -> Result<bool, String> {
        Ok(true)
    }
}

struct StubCronAdmin {
    rows: Vec<CronScheduleView>,
    triggers: Arc<AtomicUsize>,
}

impl CronAdmin for StubCronAdmin {
    fn schedules<'a>(
        &'a self,
        _task: Option<&'a str>,
        _after: Option<&'a str>,
        _limit: usize,
    ) -> ComponentFuture<'a, Result<CronSchedulePageView, ResourceError>> {
        Box::pin(async move {
            Ok(CronSchedulePageView {
                rows: self.rows.clone(),
                next: None,
            })
        })
    }

    fn trigger<'a>(&'a self, _id: &'a str) -> ComponentFuture<'a, Result<String, ResourceError>> {
        Box::pin(async move {
            self.triggers.fetch_add(1, Ordering::SeqCst);
            Ok("task-1".to_owned())
        })
    }
}

fn sample_rows() -> Vec<CronScheduleView> {
    vec![
        CronScheduleView {
            id: "cron-1".to_owned(),
            name: "daily-report".to_owned(),
            label: Some("每日经营报表".to_owned()),
            description: Some("每日早九点汇总经营指标并推送".to_owned()),
            task: "reports.daily".to_owned(),
            expression: "0 9 * * *".to_owned(),
            misfire: "latest".to_owned(),
            overlap: "allow".to_owned(),
            declared: true,
            next_fire_at: None,
        },
        CronScheduleView {
            id: "cron-2".to_owned(),
            name: "legacy-cleanup".to_owned(),
            label: None,
            description: None,
            task: "cleanup.legacy".to_owned(),
            expression: "0 2 * * *".to_owned(),
            misfire: "default".to_owned(),
            overlap: "skip".to_owned(),
            declared: false,
            next_fire_at: None,
        },
    ]
}

struct AliceCronAuthorizer;

impl Authorizer for AliceCronAuthorizer {
    fn inspect<'a>(
        &'a self,
        request: &'a AuthzRequest,
    ) -> BoxFuture<'a, Result<AuthzDecision, AuthzError>> {
        Box::pin(async move {
            if request.principal.id() == "alice" {
                Ok(AuthzDecision::allow(vec!["alice-cron".to_owned()], 0))
            } else {
                Ok(AuthzDecision::deny(
                    Vec::new(),
                    DenyReason::NoMatchingPermit,
                    0,
                ))
            }
        })
    }

    fn plan_filter<'a>(
        &'a self,
        _request: &'a FilterRequest,
    ) -> BoxFuture<'a, Result<FilterPlan, AuthzError>> {
        Box::pin(async move { Ok(FilterPlan::AllowAll) })
    }
}

fn setup_runtime(rows: Vec<CronScheduleView>) -> (LivecellRuntime, Viewer, Arc<AtomicUsize>) {
    let triggers = Arc::new(AtomicUsize::new(0));
    let admin: Arc<dyn CronAdmin> = Arc::new(StubCronAdmin {
        rows,
        triggers: triggers.clone(),
    });
    let resource = CronSchedulesResource::new(admin);
    let runtime = LivecellRuntime::default();
    let catalog = kxed_livecell::fly::i18n::catalog_builder().unwrap().build();
    let supported = catalog.locales();
    Panel::new("admin", "/admin", Arc::new(AllowAllPanel))
        .resource(resource)
        .register(&runtime)
        .unwrap();
    runtime.i18n(catalog, Locale::en(), supported).unwrap();
    let authorizer: Arc<dyn Authorizer> = Arc::new(AliceCronAuthorizer);
    let viewer = Viewer::authenticated("alice")
        .with_tenant("ops")
        .with_principal(PrincipalUid::new("user", "alice").unwrap())
        .with_authorizer(authorizer);
    (runtime, viewer, triggers)
}

#[test]
fn contract_labels_empty_copy_and_clock_icon_match_locales() {
    let zh = Language::parse("zh-CN").unwrap();
    let en = Language::parse("en").unwrap();

    assert_eq!(CronSchedulesResource::localized_label(&zh), "定时任务");
    assert_eq!(
        CronSchedulesResource::localized_plural_label(&zh),
        "定时任务"
    );
    assert_eq!(
        CronSchedulesResource::empty_heading(&zh).as_deref(),
        Some("暂无定时任务")
    );
    assert!(CronSchedulesResource::empty_description(&zh)
        .unwrap()
        .contains("手动立即执行"));

    assert_eq!(CronSchedulesResource::localized_label(&en), "Cron schedule");
    assert_eq!(
        CronSchedulesResource::localized_plural_label(&en),
        "Cron schedules"
    );
    assert_eq!(
        CronSchedulesResource::empty_heading(&en).as_deref(),
        Some("No cron schedules")
    );

    let icon = CronSchedulesResource::icon().expect("cron resource has default clock icon");
    assert_eq!(
        icon.__rendered(),
        kxed_livecell::sdui::icons::clock().__rendered()
    );
    assert!(icon.__rendered().contains("<svg"));
}

#[tokio::test]
async fn list_page_renders_localized_sidebar_icon_columns_badges_and_confirm_modal() {
    let (runtime, viewer, triggers) = setup_runtime(sample_rows());
    let zh = Locale::parse("zh-CN").unwrap();
    let clock_svg = kxed_livecell::sdui::icons::clock().__rendered().to_owned();

    let zh_page = runtime
        .mount_localized(
            "/admin/cron-schedules",
            None,
            viewer.clone(),
            None,
            zh.clone(),
        )
        .await
        .unwrap();
    let zh_html = zh_page.html.__rendered();
    assert_eq!(zh_page.chrome.title.as_deref(), Some("定时任务 · admin"));
    assert!(
        zh_html.contains(&clock_svg),
        "sidebar should render clock svg"
    );
    for expected in [
        "定时任务",
        "任务名称",
        "执行任务",
        "Cron 表达式",
        "错失策略",
        "重叠策略",
        "声明状态",
        "下次执行",
        "已声明",
        "未声明",
        "仅补最后一次",
        "允许重叠",
        "默认",
        "跳过",
        "暂未排期",
        "立即执行",
        "立即执行这个定时任务？",
        "将立即向任务队列提交一次执行，不影响后续既定排期。",
    ] {
        assert!(
            zh_html.contains(expected),
            "zh-CN html missing `{expected}`"
        );
    }

    let en_page = runtime
        .mount_localized(
            "/admin/cron-schedules",
            None,
            viewer.clone(),
            None,
            Locale::en(),
        )
        .await
        .unwrap();
    let en_html = en_page.html.__rendered();
    assert_eq!(
        en_page.chrome.title.as_deref(),
        Some("Cron schedules · admin")
    );
    assert!(
        en_html.contains(&clock_svg),
        "sidebar should render clock svg"
    );
    for expected in [
        "Cron schedules",
        "Name",
        "Task",
        "Expression",
        "Misfire",
        "Overlap",
        "Status",
        "Next fire",
        "Declared",
        "Undeclared",
        "Latest",
        "Allow",
        "Default",
        "Skip",
        "Not scheduled",
        "Trigger now",
        "Trigger this cron schedule now?",
        "Submits one immediate run to the task queue without changing the regular schedule.",
    ] {
        assert!(en_html.contains(expected), "en html missing `{expected}`");
    }

    let mut zh_live = runtime
        .test_localized("/admin/cron-schedules", viewer.clone(), zh)
        .await
        .unwrap();
    let triggered_zh = zh_live
        .call("$resource.action.trigger", [json!("cron-1")])
        .await
        .unwrap();
    let effects_zh = serde_json::to_string(&triggered_zh.effects).unwrap();
    assert!(effects_zh.contains("已触发定时任务"), "{effects_zh}");

    let mut en_live = runtime
        .test_localized("/admin/cron-schedules", viewer, Locale::en())
        .await
        .unwrap();
    let triggered_en = en_live
        .call("$resource.action.trigger", [json!("cron-1")])
        .await
        .unwrap();
    let effects_en = serde_json::to_string(&triggered_en.effects).unwrap();
    assert!(
        effects_en.contains("Cron schedule triggered"),
        "{effects_en}"
    );
    assert_eq!(triggers.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn empty_list_and_detail_page_render_localized_copy() {
    let (empty_runtime, viewer, _) = setup_runtime(Vec::new());
    let zh = Locale::parse("zh-CN").unwrap();
    let empty_zh = empty_runtime
        .mount_localized(
            "/admin/cron-schedules",
            None,
            viewer.clone(),
            None,
            zh.clone(),
        )
        .await
        .unwrap();
    assert!(empty_zh.html.__rendered().contains("暂无定时任务"));

    let empty_en = empty_runtime
        .mount_localized(
            "/admin/cron-schedules",
            None,
            viewer.clone(),
            None,
            Locale::en(),
        )
        .await
        .unwrap();
    assert!(empty_en.html.__rendered().contains("No cron schedules"));

    let (runtime, viewer, _) = setup_runtime(sample_rows());
    let view_zh = runtime
        .mount_localized(
            "/admin/cron-schedules/cron-1",
            None,
            viewer.clone(),
            None,
            zh,
        )
        .await
        .unwrap();
    let view_zh_html = view_zh.html.__rendered();
    for expected in ["计划 ID", "任务名称", "声明状态", "已声明", "暂未排期"] {
        assert!(
            view_zh_html.contains(expected),
            "detail zh missing `{expected}`"
        );
    }

    let view_en = runtime
        .mount_localized(
            "/admin/cron-schedules/cron-1",
            None,
            viewer,
            None,
            Locale::en(),
        )
        .await
        .unwrap();
    let view_en_html = view_en.html.__rendered();
    for expected in [
        "Schedule ID",
        "Name",
        "Description",
        "Status",
        "Declared",
        "Not scheduled",
    ] {
        assert!(
            view_en_html.contains(expected),
            "detail en missing `{expected}`"
        );
    }
}

#[tokio::test]
async fn list_and_detail_prefer_chinese_label_and_description_with_name_fallback() {
    let (runtime, viewer, _) = setup_runtime(sample_rows());
    let zh = Locale::parse("zh-CN").unwrap();

    let list_zh = runtime
        .mount_localized(
            "/admin/cron-schedules",
            None,
            viewer.clone(),
            None,
            zh.clone(),
        )
        .await
        .unwrap();
    let list_html = list_zh.html.__rendered();
    assert!(list_html.contains("每日经营报表"), "{list_html}");
    assert!(
        list_html.contains("每日早九点汇总经营指标并推送"),
        "{list_html}"
    );
    assert!(list_html.contains("legacy-cleanup"), "{list_html}");

    let view_labeled = runtime
        .mount_localized(
            "/admin/cron-schedules/cron-1",
            None,
            viewer.clone(),
            None,
            zh.clone(),
        )
        .await
        .unwrap();
    assert_eq!(
        view_labeled.chrome.title.as_deref(),
        Some("每日经营报表 · admin")
    );
    let view_labeled_html = view_labeled.html.__rendered();
    assert!(
        view_labeled_html.contains("每日经营报表"),
        "{view_labeled_html}"
    );
    assert!(
        view_labeled_html.contains("每日早九点汇总经营指标并推送"),
        "{view_labeled_html}"
    );

    let view_fallback = runtime
        .mount_localized("/admin/cron-schedules/cron-2", None, viewer, None, zh)
        .await
        .unwrap();
    assert_eq!(
        view_fallback.chrome.title.as_deref(),
        Some("legacy-cleanup · admin")
    );
}
