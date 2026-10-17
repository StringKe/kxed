use super::support::*;
use kxed_livecell_sdui::*;
use std::sync::{Arc, Mutex};

#[tokio::test]
async fn recovery_off_keeps_restore_markers_out_of_the_output() {
    let runtime = LivecellRuntime::default();
    let reasons = Arc::new(Mutex::new(Vec::new()));
    runtime
        .page("/form", move || FormPage {
            reasons: reasons.clone(),
        })
        .unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime.mount("/form", None, viewer.clone()).await.unwrap();
    let html = mounted.html.__rendered();
    assert!(!html.contains("data-livecell-restore"));
    // 非 live 字段与多选 combobox 的提交绑定不依赖 recovery：动作批次照样要读到它们的值与形状。
    assert!(html.contains("data-livecell-bind=\"field:note\""));
    assert!(!html.contains("data-livecell-bind=\"field:name\""));
    assert!(html.contains("data-livecell-value=\"array\""));

    let response = runtime
        .handle(write(&mounted, 0, "name", "alice"), &viewer)
        .await
        .unwrap();
    assert!(!morph_html(&response).contains("data-livecell-restore"));
}

#[tokio::test]
async fn recovery_on_renders_restore_markers_and_combobox_shape() {
    let runtime = form_runtime(Arc::new(Mutex::new(Vec::new())));
    let viewer = Viewer::anonymous();
    let mounted = runtime.mount("/form", None, viewer.clone()).await.unwrap();
    let html = mounted.html.__rendered();
    assert!(html.contains("data-livecell-restore=\"field:name\""));
    assert!(html.contains("data-livecell-restore=\"field:note\""));
    assert!(html.contains("data-livecell-value=\"array\""));
    // file input 的 value 是文件名，没有恢复价值，restore 标记必须缺席。
    assert!(!html.contains("data-livecell-restore=\"field:attachment\""));
}

#[tokio::test]
async fn sensitive_fields_stay_out_of_the_store_snapshot_and_carry_no_restore_marker() {
    let runtime = LivecellRuntime::default();
    runtime.set_recovery_enabled(true);
    runtime.page("/secrets", || SecretsPage).unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime
        .mount("/secrets", None, viewer.clone())
        .await
        .unwrap();
    assert!(mounted
        .html
        .__rendered()
        .contains("data-livecell-restore=\"field:name\""));
    assert!(!mounted
        .html
        .__rendered()
        .contains("data-livecell-restore=\"field:password\""));
    // restorable() 撤销敏感标记，password 类型本身不再决定恢复行为。
    assert!(mounted
        .html
        .__rendered()
        .contains("data-livecell-restore=\"field:pin\""));

    runtime
        .handle(write(&mounted, 0, "name", "alice"), &viewer)
        .await
        .unwrap();
    runtime
        .handle(write(&mounted, 1, "pin", "0000"), &viewer)
        .await
        .unwrap();
    let response = runtime
        .handle(write(&mounted, 2, "password", "hunter2"), &viewer)
        .await
        .unwrap();
    // 控件自身仍回显当前值（morph 不能把用户正在输入的框清空），
    // 被剥掉的是会被持久化并在重挂时回传的那两条：store 快照与 restore 标记。
    let html = morph_html(&response);
    let snapshot = html.split_once(STORE_SCRIPT).expect("store snapshot").1;
    let snapshot = snapshot
        .split_once("</script>")
        .expect("store snapshot end")
        .0;
    assert_eq!(snapshot, "{\"name\":\"alice\",\"pin\":\"0000\"}");
    assert!(
        !html.contains("data-livecell-restore=\"field:password\""),
        "{html}"
    );
}
