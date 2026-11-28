use super::support::*;
use kxed_livecell::sdui::*;
use std::sync::{Arc, Mutex};

#[tokio::test]
async fn remount_rebuilds_the_page_with_restored_form_state() {
    let runtime = form_runtime(Arc::new(Mutex::new(Vec::new())));
    let mut page = runtime.test("/form", Viewer::anonymous()).await.unwrap();
    page.set("field:name", "alice").sync().await.unwrap();

    let remounted = page
        .set("field:name", "restored")
        .set("field:note", "typed")
        .remount_on(&runtime, "/form?reply=1")
        .await
        .unwrap();
    assert_eq!(remounted.restored(), 2);
    // 重挂后的 DOM 由 schema 层字段重新渲染，回传的脏值必须回到控件本身。
    remounted
        .assert_see(STORE_SCRIPT)
        .assert_see("\"name\":\"restored\"")
        .assert_see("\"note\":\"typed\"")
        .assert_see("value=\"restored\"");
}
