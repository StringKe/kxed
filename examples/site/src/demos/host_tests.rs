//! 文档页上的示例经真实的页面往返：事件到达 DocPage，由示例各自处理，状态留在本页。

use super::tests::document;
use kxed::plugins::livecell::{Effect, Viewer};
use kxed::serde_json::json;

const SDUI: &str = "/docs/reference/sdui";

#[kxed::tokio::test(flavor = "multi_thread")]
async fn pagination_and_tree_state_live_in_the_page_and_do_not_disturb_each_other() {
    let (runtime, mut running) = document().await;
    let mut pager = runtime
        .test(&format!("{SDUI}/data-display"), Viewer::anonymous())
        .await
        .expect("mounts");
    pager.assert_see("发票 001");
    pager
        .call("$pagination.invoices.$page", [json!(3)])
        .await
        .expect("page change");
    pager.assert_see("发票 011");
    pager.assert_dont_see("发票 001");

    let mut tree = runtime
        .test(&format!("{SDUI}/trees"), Viewer::anonymous())
        .await
        .expect("mounts");
    tree.assert_dont_see(">main.rs<");
    tree.call("$tree.files.$toggle", [json!("src")])
        .await
        .expect("expand");
    tree.assert_see(">main.rs<");
    running.shutdown().await.expect("harness stops");
}

#[kxed::tokio::test(flavor = "multi_thread")]
async fn the_table_loads_on_mount_and_signup_validation_reports_per_field() {
    let (runtime, mut running) = document().await;
    let table = runtime
        .test(&format!("{SDUI}/tables"), Viewer::anonymous())
        .await
        .expect("mounts");
    table.assert_see("Ada Lovelace");

    let mut form = runtime
        .test(&format!("{SDUI}/validation-submit"), Viewer::anonymous())
        .await
        .expect("mounts");
    form.call("signup_submit", []).await.expect("handled");
    let rejected = form.effects().iter().any(|effect| matches!(effect, Effect::Validation { errors } if errors.get("signup_email").is_some()));
    assert!(rejected, "an empty form reports the email field");
    form.set("field:signup_email", "ada@example.com")
        .set("field:signup_password", "correct horse")
        .call("signup_submit", [])
        .await
        .expect("handled");
    let accepted = form
        .effects()
        .iter()
        .all(|effect| !matches!(effect, Effect::Validation { .. }));
    assert!(accepted, "a valid form reports nothing");
    running.shutdown().await.expect("harness stops");
}

#[kxed::tokio::test(flavor = "multi_thread")]
async fn server_driven_demos_answer_their_own_events() {
    let (runtime, mut running) = document().await;
    let mut echo = runtime
        .test(&format!("{SDUI}/field-events"), Viewer::anonymous())
        .await
        .expect("mounts");
    echo.set("field:live_query", "kxed")
        .sync()
        .await
        .expect("live field");
    echo.assert_see("服务端收到：kxed");

    let mut list = runtime
        .test("/docs/reference/livecell/render-morph", Viewer::anonymous())
        .await
        .expect("mounts");
    list.call("message_add", []).await.expect("handled");
    assert!(list
        .effects()
        .iter()
        .any(|effect| matches!(effect, Effect::StreamInsert { name, .. } if name == "messages")));
    running.shutdown().await.expect("harness stops");
}
