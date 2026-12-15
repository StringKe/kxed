use super::{CronAdmin, CronSchedulePageView, CronScheduleView, CronSchedulesResource};
use kxed_core::auth::{
    Authorizer, AuthzDecision, AuthzError, AuthzRequest, BoxFuture, DenyReason, FilterPlan,
    FilterRequest, PrincipalUid,
};
use kxed_livecell::fly::panel::{Panel, PanelAccess};
use kxed_livecell::fly::sdui::{Language, LivecellRuntime, Locale, Viewer};
use kxed_livecell::fly::{ActionTarget, ResourceContract, ResourceError, ResourceErrorKind};
use kxed_livecell::ComponentFuture;
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

struct AllowAllPanel;

impl PanelAccess for AllowAllPanel {
    async fn allows(&self, _panel: &str, _viewer: &Viewer, _path: &str) -> Result<bool, String> {
        Ok(true)
    }
}

struct StubCronAdmin {
    rows: Arc<Mutex<Vec<CronScheduleView>>>,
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
                rows: self.rows.lock().unwrap().clone(),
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

    fn pause<'a>(&'a self, id: &'a str) -> ComponentFuture<'a, Result<(), ResourceError>> {
        Box::pin(async move { self.set_paused(id, true) })
    }

    fn resume<'a>(&'a self, id: &'a str) -> ComponentFuture<'a, Result<(), ResourceError>> {
        Box::pin(async move { self.set_paused(id, false) })
    }
}

impl StubCronAdmin {
    fn set_paused(&self, id: &str, paused: bool) -> Result<(), ResourceError> {
        let mut rows = self.rows.lock().unwrap();
        let row = rows
            .iter_mut()
            .find(|row| row.id == id)
            .ok_or_else(|| ResourceError::operation(ResourceErrorKind::NotFound))?;
        row.paused = paused;
        Ok(())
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
            paused: false,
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
            paused: true,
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

fn viewer_named(name: &str) -> Viewer {
    let authorizer: Arc<dyn Authorizer> = Arc::new(AliceCronAuthorizer);
    Viewer::authenticated(name)
        .with_tenant("ops")
        .with_principal(PrincipalUid::new("user", name).unwrap())
        .with_authorizer(authorizer)
}

fn setup_resource(rows: Vec<CronScheduleView>) -> (CronSchedulesResource, Arc<AtomicUsize>) {
    let triggers = Arc::new(AtomicUsize::new(0));
    let admin: Arc<dyn CronAdmin> = Arc::new(StubCronAdmin {
        rows: Arc::new(Mutex::new(rows)),
        triggers: triggers.clone(),
    });
    (CronSchedulesResource::new(admin), triggers)
}

fn setup_runtime(rows: Vec<CronScheduleView>) -> (LivecellRuntime, Viewer, Arc<AtomicUsize>) {
    let (resource, triggers) = setup_resource(rows);
    let runtime = LivecellRuntime::default();
    let catalog = kxed_livecell::fly::i18n::catalog_builder().unwrap().build();
    let supported = catalog.locales();
    Panel::new("admin", "/admin", Arc::new(AllowAllPanel))
        .resource(resource)
        .register(&runtime)
        .unwrap();
    runtime.i18n(catalog, Locale::en(), supported).unwrap();
    (runtime, viewer_named("alice"), triggers)
}

fn assert_contains_all(html: &str, expected: &str, label: &str) {
    for item in expected.split('|') {
        assert!(html.contains(item), "{label} missing `{item}`");
    }
}

async fn authz(
    res: &CronSchedulesResource,
    viewer: &Viewer,
    action: &str,
    id: Option<&str>,
) -> bool {
    let owned = id.map(str::to_owned);
    res.authorize_action(viewer, action, owned.as_ref())
        .await
        .unwrap()
}

async fn run_record(
    resource: &CronSchedulesResource,
    viewer: &Viewer,
    action: &str,
    id: &str,
) -> Result<(), ResourceError> {
    resource
        .run_action(
            viewer,
            action,
            &ActionTarget::Record(id.to_owned()),
            &json!(null),
        )
        .await
}

async fn run_err(
    res: &CronSchedulesResource,
    viewer: &Viewer,
    action: &str,
    id: &str,
) -> ResourceErrorKind {
    run_record(res, viewer, action, id)
        .await
        .unwrap_err()
        .kind()
}

async fn mount(
    runtime: &LivecellRuntime,
    path: &str,
    viewer: &Viewer,
    locale: Locale,
) -> kxed_livecell::MountedPage {
    runtime
        .mount_localized(path, None, viewer.clone(), None, locale)
        .await
        .unwrap()
}

async fn call_effects(
    runtime: &LivecellRuntime,
    viewer: &Viewer,
    locale: Locale,
    action: &str,
    id: &str,
) -> String {
    let mut live = runtime
        .test_localized("/admin/cron-schedules", viewer.clone(), locale)
        .await
        .unwrap();
    let res = live.call(action, [json!(id)]).await.unwrap();
    serde_json::to_string(&res.effects).unwrap()
}

fn assert_csp_subset(html: &str) {
    let forbidden = ["=>", "?.", "`", "window", "document", "function", "return"];
    let mut rest = html;
    while let Some(at) = rest.find("=\"") {
        let start = rest[..at]
            .rfind(|c: char| c.is_whitespace() || c == '<')
            .map_or(0, |i| i + 1);
        let name = &rest[start..at];
        let val_start = at + 2;
        let Some(len) = rest[val_start..].find('"') else {
            break;
        };
        if name.starts_with("x-") || name.starts_with(':') || name.starts_with('@') {
            assert_ne!(name, "x-html", "x-html forbidden: {html}");
            let val = &rest[val_start..val_start + len];
            for tok in forbidden {
                assert!(!val.contains(tok), "{name}=\"{val}\" uses `{tok}`");
            }
        }
        rest = &rest[val_start + len + 1..];
    }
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
    assert_eq!(icon.as_str(), kxed_livecell::sdui::icons::clock().as_str());
    assert!(icon.as_str().contains("<svg"));
}

#[tokio::test]
async fn list_page_renders_localized_sidebar_icon_columns_badges_and_confirm_modal() {
    let (runtime, viewer, triggers) = setup_runtime(sample_rows());
    let zh = Locale::parse("zh-CN").unwrap();
    let clock_svg = kxed_livecell::sdui::icons::clock().as_str().to_owned();

    let zh_page = mount(&runtime, "/admin/cron-schedules", &viewer, zh.clone()).await;
    let zh_html = zh_page.html.as_str();
    assert_eq!(zh_page.chrome.title.as_deref(), Some("定时任务 · admin"));
    assert!(
        zh_html.contains(&clock_svg),
        "sidebar should render clock svg"
    );
    assert_contains_all(
        zh_html,
        "定时任务|任务名称|执行任务|Cron 表达式|错失策略|重叠策略|状态|运行中|已暂停|暂停这个定时任务？|暂停后不会按既定排期自动触发|kxed-action-toggle|刷新|声明状态|下次执行|已声明|未声明|仅补最后一次|允许重叠|默认|跳过|暂未排期|立即执行|立即执行这个定时任务？|将立即向任务队列提交一次执行，不影响后续既定排期。",
        "zh-CN html",
    );
    assert_csp_subset(zh_html);

    let en_page = mount(&runtime, "/admin/cron-schedules", &viewer, Locale::en()).await;
    let en_html = en_page.html.as_str();
    assert_eq!(
        en_page.chrome.title.as_deref(),
        Some("Cron schedules · admin")
    );
    assert!(
        en_html.contains(&clock_svg),
        "sidebar should render clock svg"
    );
    assert_contains_all(
        en_html,
        "Cron schedules|Name|Task|Expression|Misfire|Overlap|Status|Active|Paused|Pause this cron schedule?|kxed-action-toggle|aria-checked=\"true\"|aria-checked=\"false\"|$resource.action.resume|.$reload\"|Refresh|Next fire|Declared|Undeclared|Latest|Allow|Default|Skip|Not scheduled|Trigger now|Trigger this cron schedule now?|Submits one immediate run to the task queue without changing the regular schedule.",
        "en html",
    );
    assert_csp_subset(en_html);

    let effects_zh =
        call_effects(&runtime, &viewer, zh, "$resource.action.trigger", "cron-1").await;
    assert!(effects_zh.contains("已触发定时任务"), "{effects_zh}");
    let effects_en = call_effects(
        &runtime,
        &viewer,
        Locale::en(),
        "$resource.action.trigger",
        "cron-1",
    )
    .await;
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
    let empty_zh = mount(&empty_runtime, "/admin/cron-schedules", &viewer, zh.clone()).await;
    assert!(empty_zh.html.contains("暂无定时任务"));

    let empty_en = mount(
        &empty_runtime,
        "/admin/cron-schedules",
        &viewer,
        Locale::en(),
    )
    .await;
    assert!(empty_en.html.contains("No cron schedules"));

    let (runtime, viewer, _) = setup_runtime(sample_rows());
    let view_zh = mount(&runtime, "/admin/cron-schedules/cron-1", &viewer, zh).await;
    let view_zh_html = view_zh.html.as_str();
    assert_contains_all(
        view_zh_html,
        "计划 ID|任务名称|状态|运行中|暂停|声明状态|已声明|暂未排期",
        "detail zh",
    );
    assert_csp_subset(view_zh_html);

    let view_en = mount(
        &runtime,
        "/admin/cron-schedules/cron-1",
        &viewer,
        Locale::en(),
    )
    .await;
    let view_en_html = view_en.html.as_str();
    assert_contains_all(
        view_en_html,
        "Schedule ID|Name|Description|Status|Active|kxed-popconfirm-panel|Pause this cron schedule?|Declared|Not scheduled",
        "detail en",
    );
    assert_csp_subset(view_en_html);
}

#[tokio::test]
async fn list_and_detail_prefer_chinese_label_and_description_with_name_fallback() {
    let (runtime, viewer, _) = setup_runtime(sample_rows());
    let zh = Locale::parse("zh-CN").unwrap();

    let list_zh = mount(&runtime, "/admin/cron-schedules", &viewer, zh.clone()).await;
    let list_html = list_zh.html.as_str();
    assert!(list_html.contains("每日经营报表"), "{list_html}");
    assert!(
        list_html.contains("每日早九点汇总经营指标并推送"),
        "{list_html}"
    );
    assert!(list_html.contains("legacy-cleanup"), "{list_html}");

    let view_labeled = mount(
        &runtime,
        "/admin/cron-schedules/cron-1",
        &viewer,
        zh.clone(),
    )
    .await;
    assert_eq!(
        view_labeled.chrome.title.as_deref(),
        Some("每日经营报表 · admin")
    );
    assert!(view_labeled.html.contains("每日经营报表"));
    assert!(view_labeled.html.contains("每日早九点汇总经营指标并推送"));

    let view_fallback = mount(&runtime, "/admin/cron-schedules/cron-2", &viewer, zh).await;
    assert_eq!(
        view_fallback.chrome.title.as_deref(),
        Some("legacy-cleanup · admin")
    );
}

#[tokio::test]
async fn pause_and_resume_enforce_authz_state_flip_and_unknown_id() {
    let (resource, _) = setup_resource(sample_rows());
    let op = viewer_named("alice");
    let guest = viewer_named("bob");

    assert!(!authz(&resource, &guest, "pause", Some("cron-1")).await);
    assert!(!authz(&resource, &op, "pause", None).await);
    assert!(!authz(&resource, &op, "pause", Some("missing")).await);
    assert!(!authz(&resource, &op, "unknown", Some("cron-1")).await);
    assert!(authz(&resource, &op, "pause", Some("cron-1")).await);
    assert!(!authz(&resource, &op, "resume", Some("cron-1")).await);
    assert!(authz(&resource, &op, "resume", Some("cron-2")).await);
    assert!(!authz(&resource, &op, "pause", Some("cron-2")).await);

    assert_eq!(
        run_err(&resource, &guest, "pause", "cron-1").await,
        ResourceErrorKind::Denied
    );
    assert_eq!(
        resource
            .run_action(&op, "pause", &ActionTarget::Page, &json!(null))
            .await
            .unwrap_err()
            .kind(),
        ResourceErrorKind::Invalid
    );
    assert_eq!(
        run_err(&resource, &op, "pause", "missing").await,
        ResourceErrorKind::NotFound
    );
    assert_eq!(
        run_err(&resource, &op, "resume", "cron-1").await,
        ResourceErrorKind::Conflict
    );

    run_record(&resource, &op, "pause", "cron-1").await.unwrap();
    assert!(!authz(&resource, &op, "pause", Some("cron-1")).await);
    assert!(authz(&resource, &op, "resume", Some("cron-1")).await);
    assert_eq!(
        run_err(&resource, &op, "pause", "cron-1").await,
        ResourceErrorKind::Conflict
    );
    run_record(&resource, &op, "resume", "cron-1")
        .await
        .unwrap();
    assert!(authz(&resource, &op, "pause", Some("cron-1")).await);

    let (runtime, viewer, _) = setup_runtime(sample_rows());
    let zh = Locale::parse("zh-CN").unwrap();
    let paused = call_effects(&runtime, &viewer, zh, "$resource.action.pause", "cron-1").await;
    assert!(paused.contains("已暂停定时任务"), "{paused}");
    let resumed = call_effects(
        &runtime,
        &viewer,
        Locale::en(),
        "$resource.action.resume",
        "cron-1",
    )
    .await;
    assert!(resumed.contains("Cron schedule resumed"), "{resumed}");
}
