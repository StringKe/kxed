//! `/` 页面里绑定 `contact.save` 的联系人表单：即时校验与提交走同一个 procedure，字段错误落在对应字段上，合法提交才计数。

use super::{PageA, SAVES};
use kxed::plugins::livecell::{Effect, LiveTest, LivecellPlugin, LivecellRuntime, Viewer};
use kxed::serde_json::{json, Value};
use kxed::testing::{PluginHarness, RunningPluginHarness};
use std::sync::atomic::Ordering;

async fn booted() -> (LivecellRuntime, RunningPluginHarness) {
    let plugin = LivecellPlugin::new().page("/", PageA::default).unwrap();
    let runtime = plugin.runtime();
    let running = PluginHarness::new()
        .config_override("livecell.forward.enabled", json!("false"))
        .plugin(plugin)
        .boot()
        .await
        .unwrap();
    (runtime, running)
}

/// 最近一次响应里的字段错误：字段路径到文案。
fn errors(page: &LiveTest<'_>) -> Value {
    page.effects()
        .iter()
        .find_map(|effect| match effect {
            Effect::Validation { errors } => Some(errors.clone()),
            _ => None,
        })
        .unwrap_or(Value::Null)
}

#[kxed::tokio::test(flavor = "multi_thread")]
async fn relocate_modal_country_change_rewrites_city_options_and_value() {
    let (runtime, mut running) = booted().await;
    let mut page = runtime.test("/", Viewer::anonymous()).await.unwrap();
    assert!(!page.html().contains("$modal:relocate.city"));

    page.set("field:$ui:modal:relocate", true)
        .sync()
        .await
        .unwrap();
    assert!(page.html().contains("$modal:relocate.city"));
    assert!(!page.html().contains("Tokyo"));

    page.set("field:$modal:relocate.country", "jp")
        .sync()
        .await
        .unwrap();
    page.assert_see("Tokyo").assert_no_errors();
    assert!(
        page.html().contains(r#"value="osaka""#),
        "the server-written city is rendered: {}",
        page.html()
    );
    running.shutdown().await.unwrap();
}

#[kxed::tokio::test(flavor = "multi_thread")]
async fn live_validation_and_submit_land_errors_on_their_fields_and_a_valid_submit_counts_once() {
    let (runtime, mut running) = booted().await;
    let mut page = runtime.test("/", Viewer::anonymous()).await.unwrap();

    page.set("field:email", "not-an-email")
        .sync()
        .await
        .unwrap();
    assert!(errors(&page).get("email").is_some(), "{}", errors(&page));
    page.set("field:plan", "enterprise")
        .set("field:department", " ")
        .sync()
        .await
        .unwrap();
    let live = errors(&page);
    assert_eq!(
        live["department"],
        json!(["Department is required for enterprise accounts"]),
        "{live}"
    );

    let before = SAVES.load(Ordering::Acquire);
    page.set("field:name", "Ada")
        .call("save", [])
        .await
        .unwrap();
    let refused = errors(&page);
    assert!(
        refused.get("email").is_some() && refused.get("terms").is_some(),
        "{refused}"
    );
    assert_eq!(refused["terms"], json!(["Accept the terms to continue"]));
    assert_eq!(
        SAVES.load(Ordering::Acquire),
        before,
        "a refused submit does not count"
    );

    for (field, value) in [
        ("field:email", json!("ada@example.com")),
        ("field:department", json!("Research")),
        ("field:terms", json!(true)),
    ] {
        page.set(field, value).sync().await.unwrap();
    }
    assert_eq!(
        errors(&page),
        Value::Null,
        "every touched field is valid once the last one is fixed"
    );
    page.call("save", []).await.unwrap();
    page.assert_no_errors().assert_redirect("/b");
    assert_eq!(SAVES.load(Ordering::Acquire), before + 1);
    running.shutdown().await.unwrap();
}
