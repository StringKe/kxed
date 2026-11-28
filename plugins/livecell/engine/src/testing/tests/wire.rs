use super::{runtime, Done, Lookup};
use crate::{LivecellRuntime, RuntimeError, Viewer};
use serde_json::json;

/// `query` 是只读命令：`set` 攒下的字段不随它发出也不丢，之后的 `sync` 仍把它们送到服务端。
#[tokio::test]
async fn query_keeps_the_pending_fields_for_the_next_write() {
    let runtime = LivecellRuntime::default();
    runtime.page("/lookup", Lookup::default).unwrap();
    let mut page = runtime.test("/lookup", Viewer::anonymous()).await.unwrap();
    let response = page.set("name", "Ada").query("read", []).await.unwrap();
    assert_eq!(response.returns, [json!(7)]);
    page.assert_dont_see("Ada");
    page.sync().await.unwrap();
    page.assert_see("lookup Ada");
}

/// 导航与浏览器换页一样丢弃原页面攒下的字段更新：换页之后没有可发的更新，空的 `sync` 被协议拒绝，未发出的字段到不了目标页面。
#[tokio::test]
async fn navigate_discards_the_pending_fields_of_the_old_page() {
    let runtime = runtime();
    runtime.page("/done", Done::default).unwrap();
    let mut page = runtime.test("/counter", Viewer::anonymous()).await.unwrap();
    let moved = page
        .set("name", "Ada")
        .navigate("/done")
        .await
        .unwrap()
        .page
        .clone();
    page.assert_see("done page").assert_dont_see("counted");
    assert_eq!(page.response().unwrap().page, moved);
    let empty = page.sync().await.err();
    assert!(
        matches!(empty, Some(RuntimeError::InvalidMessage)),
        "{empty:?}"
    );
    page.assert_dont_see("Ada");
}
