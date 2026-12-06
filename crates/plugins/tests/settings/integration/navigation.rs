//! 设置页挂进 Panel：导航条目只对运维显示，非运维直接打开地址仍是 403，角色读不出时整页 503。

use crate::support::{serving, sqlite, Billing};
use kxed_core::testing::RunningPluginHarness;
use kxed_livecell::fly::account::Operators;
use kxed_livecell::fly::sdui::{
    Html, LiveComponent, LiveErrorKind, LivecellRuntime, MountError, RenderCtx, Viewer,
};
use kxed_livecell::fly::{Panel, PanelAccess, ResourceError, ResourceErrorKind};
use kxed_plugins::settings::SettingsPage;
use std::sync::Arc;

const ENTRY: &str = "href=\"/ops/settings/billing\"";

struct Open;

impl PanelAccess for Open {
    async fn allows(&self, _: &str, _: &Viewer, _: &str) -> Result<bool, String> {
        Ok(true)
    }
}

struct Home;

impl LiveComponent for Home {
    fn render(&self, _: RenderCtx<'_>) -> Html {
        Html::text("Ops home")
    }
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
        Operators::in_tenant("ops", ["operator"]),
        role_of,
    )
    .unwrap();
    let gate = page.clone();
    let runtime = LivecellRuntime::default();
    Panel::new("ops", "/ops", Arc::new(Open))
        .page("home", "Home", || Home)
        .authorized_page(
            "settings/billing",
            "Billing",
            move || page.clone(),
            move |viewer| gate.allows(viewer),
        )
        .register(&runtime)
        .unwrap();
    runtime
}

fn viewer(subject: &str) -> Viewer {
    Viewer::authenticated(subject)
        .with_guard("web")
        .with_tenant("ops")
}

async fn home(runtime: &LivecellRuntime, subject: &str) -> Result<String, MountError> {
    let page = runtime.mount("/ops/home", None, viewer(subject)).await?;
    Ok(page.html.__rendered().to_string())
}

async fn opened(runtime: &LivecellRuntime, subject: &str) -> Result<(), LiveErrorKind> {
    match runtime
        .mount("/ops/settings/billing", None, viewer(subject))
        .await
    {
        Ok(_) => Ok(()),
        Err(MountError::Component(error)) => Err(error.kind()),
        Err(other) => panic!("unexpected mount error {other:?}"),
    }
}

#[tokio::test]
async fn only_operators_see_the_settings_entry_and_members_still_get_a_403() {
    let db = sqlite();
    let mut running = serving(&db.url).boot().await.unwrap();
    let runtime = runtime(&running);

    let operator = home(&runtime, "1").await.unwrap();
    assert!(operator.contains(ENTRY), "{operator}");
    assert_eq!(opened(&runtime, "1").await, Ok(()));

    let member = home(&runtime, "2").await.unwrap();
    assert!(!member.contains(ENTRY), "{member}");
    assert!(member.contains("Ops home"), "{member}");
    assert_eq!(opened(&runtime, "2").await, Err(LiveErrorKind::Forbidden));

    let unreadable = home(&runtime, "3").await;
    assert!(
        matches!(&unreadable, Err(MountError::Component(error)) if error.kind() == LiveErrorKind::Unavailable),
        "an unreadable role is a retryable 503, not a hidden entry"
    );
    running.shutdown().await.unwrap();
}
