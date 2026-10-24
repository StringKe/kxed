//! `with_panels` 回调经 `FlyPanels::queue_admin()` 拿到 facade 发布的 `Arc<dyn QueueAdmin>`，在回调里注册的队列页与死信页对运维渲染出来。

use super::service::Directory;
use kxed::plugins::livecell::fly::account::Operators;
use kxed::plugins::livecell::fly::ops::{DeadLettersResource, QueuesResource};
use kxed::plugins::livecell::fly::{Panel, PanelAccess, ResourceError};
use kxed::plugins::livecell::{FlyAccountPlugin, FlyAccounts, LivecellPlugin, Viewer};
use kxed::plugins::seaorm::SeaOrmPlugin;
use kxed::App;
use serde_json::json;
use std::sync::{Arc, Mutex};

/// 页面开放与否由两页自己的运维判定决定，Panel 这一层全部放行，不依赖真实登录。
struct Open;

impl PanelAccess for Open {
    async fn allows(&self, _: &str, _: &Viewer, _: &str) -> Result<bool, String> {
        Ok(true)
    }
}

async fn role_of(viewer: Viewer) -> Result<Option<String>, ResourceError> {
    Ok((viewer.subject() == Some("1001")).then(|| "operator".to_owned()))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_queue_admin_reaches_the_panels_callback_and_its_pages_render() {
    let accounts =
        Arc::new(FlyAccounts::new("/account", "/ops", Arc::new(Directory::default())).unwrap());
    let livecell = LivecellPlugin::new();
    let runtime = livecell.runtime();
    let registered = runtime.clone();
    let reached = Arc::new(Mutex::new(false));
    let seen = reached.clone();
    let accounts_plugin = FlyAccountPlugin::database(accounts).with_panels(move |ready| {
        let admin = ready
            .queue_admin()
            .ok_or("the facade publishes the queue admin")?;
        *seen.lock().unwrap() = true;
        let operators = Operators::new("ops", ["operator"]);
        Panel::new("ops", "/ops", Arc::new(Open))
            .resource(QueuesResource::new(
                admin.clone(),
                operators.clone(),
                role_of,
            )?)
            .resource(DeadLettersResource::new(admin, operators, role_of)?)
            .register(&registered)?;
        Ok(())
    });
    let config =
        crate::transport_limits::transport_config(&[("session.cookie.secure", json!(false))])
            .with_override("database.url", json!("sqlite::memory:"))
            .unwrap();
    let running = App::new()
        .config(config)
        .plugin(SeaOrmPlugin::new())
        .plugin(accounts_plugin)
        .plugin(livecell)
        .start()
        .await
        .unwrap();
    assert!(
        *reached.lock().unwrap(),
        "the callback ran with a queue admin"
    );

    let operator = Viewer::authenticated("1001")
        .with_guard("user")
        .with_tenant("ops");
    let render = |path: &'static str, viewer: Viewer| {
        let runtime = runtime.clone();
        async move {
            runtime
                .mount(path, None, viewer)
                .await
                .expect(path)
                .html
                .__rendered()
                .to_string()
        }
    };
    let queues = render("/ops/queues", operator.clone()).await;
    assert!(queues.contains("Queues"), "{queues}");
    assert!(!queues.contains("data-status=\"403\""), "{queues}");
    assert!(!queues.contains("data-state=\"error\""), "{queues}");
    let dead = render("/ops/dead-letters", operator).await;
    assert!(dead.contains("No dead letters"), "{dead}");
    assert!(!dead.contains("data-state=\"error\""), "{dead}");
    let outsider = Viewer::authenticated("1002")
        .with_guard("user")
        .with_tenant("ops");
    let denied = render("/ops/dead-letters", outsider).await;
    assert!(denied.contains("data-status=\"403\""), "{denied}");

    running.shutdown().await.unwrap();
}
