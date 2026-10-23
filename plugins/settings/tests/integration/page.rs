//! Fly 设置页经 `LiveTest` 走浏览器同一条 wire 路径：运维按字段保存，同一页连续保存不与自己冲突；
//! 打开页面后别人先保存时显示冲突提示、存储保持对方的值；非运维与角色读不出时不出页。

use crate::support::{serving, sqlite, Billing};
use kxed_core::testing::RunningPluginHarness;
use kxed_livecell_fly::account::Operators;
use kxed_livecell_fly::sdui::{
    ClientKind, ClientMessage, ComponentCall, ComponentUpdate, Effect, LiveErrorKind,
    LivecellRuntime, MountError, ServerMessage, Viewer, PROTOCOL_VERSION,
};
use kxed_livecell_fly::{ResourceError, ResourceErrorKind};
use kxed_plugin_settings::{AppCtxSettings, SettingsPage};
use serde_json::{json, Value};

const PATH: &str = "/ops/settings/billing";
const SAVE: &str = "$settings.save";

fn viewer(subject: &str, tenant: &str) -> Viewer {
    Viewer::authenticated(subject)
        .with_guard("web")
        .with_tenant(tenant)
}

/// subject 1 是运维，2 是运维租户里的普通成员，3 的角色读不出来。
async fn role_of(viewer: Viewer) -> Result<Option<String>, ResourceError> {
    match viewer.subject() {
        Some("1") => Ok(Some("operator".to_owned())),
        Some("2") => Ok(Some("member".to_owned())),
        _ => Err(ResourceError::operation(ResourceErrorKind::Failed)),
    }
}

fn runtime(running: &RunningPluginHarness) -> LivecellRuntime {
    let page = SettingsPage::<Billing>::new(
        running.app().clone(),
        Operators::new("ops", ["operator"]),
        role_of,
    )
    .unwrap();
    let runtime = LivecellRuntime::default();
    runtime.set_recovery_enabled(true);
    runtime.page(PATH, move || page.clone()).unwrap();
    runtime
}

fn update(path: &str, value: Value) -> ComponentUpdate {
    ComponentUpdate {
        path: path.to_owned(),
        value,
    }
}

/// 换进程重挂：浏览器带着合并后的 store 快照（表单输入与记下的基准版本）请求新 page。
fn remount(dead: &ServerMessage, updates: Vec<ComponentUpdate>) -> ClientMessage {
    ClientMessage {
        version: PROTOCOL_VERSION,
        connection: "stale-connection".to_owned(),
        page: dead.page.clone(),
        guard: None,
        csrf: "stale-csrf".to_owned(),
        revision: dead.revision,
        event_id: "remount-1".to_owned(),
        kind: ClientKind::Remount,
        target: PATH.to_owned(),
        payload: json!({}),
        updates,
        calls: Vec::new(),
    }
}

fn save_on(page: &ServerMessage, viewer: &Viewer) -> ClientMessage {
    ClientMessage {
        version: PROTOCOL_VERSION,
        connection: page.connection.clone().unwrap(),
        page: page.page.clone(),
        guard: viewer.guard().map(str::to_owned),
        csrf: page.csrf.clone().unwrap(),
        revision: page.revision,
        event_id: "save-after-remount".to_owned(),
        kind: ClientKind::Event,
        target: "$batch".to_owned(),
        payload: json!({}),
        updates: Vec::new(),
        calls: vec![ComponentCall {
            method: SAVE.to_owned(),
            params: Vec::new(),
            metadata: json!({}),
        }],
    }
}

fn morphed(message: &ServerMessage) -> String {
    message
        .effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Morph { html, .. } => Some(html.clone()),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn a_remount_keeps_the_version_the_edit_started_from_and_reports_the_conflict() {
    let db = sqlite();
    let mut running = serving(&db.url).boot().await.unwrap();
    let runtime = runtime(&running);
    let operator = viewer("1", "ops");
    let mut page = runtime.test(PATH, operator.clone()).await.unwrap();
    page.set("field:trial_days", "30");
    let edited = page.sync().await.unwrap().clone();

    // A 编辑期间 B 保存；A 的 page 所在进程随后下线，浏览器带着 store 快照重挂到新进程。
    let theirs = Billing {
        trial_days: 60,
        ..Billing::default()
    };
    running.app().save_settings(&theirs, 0).await.unwrap();
    let snapshot = vec![
        update("field:trial_days", json!("30")),
        update("field:_settings_version", json!(0)),
    ];
    let remounted = runtime
        .remount(remount(&edited, snapshot), &operator, None)
        .await
        .unwrap();
    let saved = runtime
        .handle(save_on(&remounted.response, &operator), &operator)
        .await
        .unwrap();
    assert!(
        morphed(&saved).contains("Someone else saved these settings"),
        "{}",
        morphed(&saved)
    );
    assert_eq!(
        running.app().settings::<Billing>().await.unwrap(),
        (theirs, 1)
    );
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn an_operator_saves_the_fields_and_keeps_saving_on_the_same_page() {
    let db = sqlite();
    let mut running = serving(&db.url).boot().await.unwrap();
    let runtime = runtime(&running);
    let mut page = runtime.test(PATH, viewer("1", "ops")).await.unwrap();
    page.assert_see("Trial days")
        .assert_see("Invoice prefix")
        .assert_dont_see("Plans");

    page.set("field:trial_days", "30")
        .set("field:invoice_prefix", "ORD");
    page.call(SAVE, []).await.unwrap();
    page.assert_no_errors();
    let (saved, version) = running.app().settings::<Billing>().await.unwrap();
    assert_eq!(
        (saved.trial_days, saved.invoice_prefix.as_str(), version),
        (30, "ORD", 1)
    );
    assert_eq!(
        saved.plans,
        ["basic"],
        "a skipped field keeps its stored value"
    );

    page.set("field:trial_days", "45");
    page.call(SAVE, []).await.unwrap();
    page.assert_no_errors();
    assert_eq!(running.app().settings::<Billing>().await.unwrap().1, 2);

    page.set("field:trial_days", "4.5");
    page.call(SAVE, []).await.unwrap();
    page.assert_has_errors();
    assert_eq!(running.app().settings::<Billing>().await.unwrap().1, 2);
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_save_after_someone_else_saved_shows_the_conflict_and_keeps_their_value() {
    let db = sqlite();
    let mut running = serving(&db.url).boot().await.unwrap();
    let runtime = runtime(&running);
    let mut page = runtime.test(PATH, viewer("1", "ops")).await.unwrap();

    let theirs = Billing {
        trial_days: 60,
        ..Billing::default()
    };
    running.app().save_settings(&theirs, 0).await.unwrap();
    page.set("field:trial_days", "30");
    page.call(SAVE, []).await.unwrap();
    page.assert_see("Someone else saved these settings")
        .assert_see("Reload");
    assert_eq!(
        running.app().settings::<Billing>().await.unwrap(),
        (theirs.clone(), 1)
    );

    // 冲突后版本不前移：再保存仍是冲突，重新打开页面才在对方的值上修改。
    page.call(SAVE, []).await.unwrap();
    assert_eq!(
        running.app().settings::<Billing>().await.unwrap(),
        (theirs, 1)
    );
    let mut reloaded = runtime.test(PATH, viewer("1", "ops")).await.unwrap();
    reloaded.set("field:trial_days", "31");
    reloaded.call(SAVE, []).await.unwrap();
    reloaded
        .assert_no_errors()
        .assert_dont_see("Someone else saved these settings");
    assert_eq!(running.app().settings::<Billing>().await.unwrap().1, 2);
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn members_get_a_403_and_an_unreadable_role_a_503() {
    let db = sqlite();
    let mut running = serving(&db.url).boot().await.unwrap();
    let runtime = runtime(&running);
    for (viewer, expected) in [
        (viewer("2", "ops"), LiveErrorKind::Forbidden),
        (viewer("1", "acme"), LiveErrorKind::Forbidden),
        (Viewer::anonymous(), LiveErrorKind::Forbidden),
        (viewer("3", "ops"), LiveErrorKind::Unavailable),
    ] {
        let Err(MountError::Component(error)) = runtime.test(PATH, viewer).await else {
            panic!("the page must not mount for {expected:?}");
        };
        assert_eq!(error.kind(), expected);
    }
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn operators_without_roles_cannot_build_the_page() {
    let db = sqlite();
    let mut running = serving(&db.url).boot().await.unwrap();
    let built = SettingsPage::<Billing>::new(
        running.app().clone(),
        Operators::new("ops", Vec::<String>::new()),
        role_of,
    );
    assert!(built.is_err());
    running.shutdown().await.unwrap();
}
