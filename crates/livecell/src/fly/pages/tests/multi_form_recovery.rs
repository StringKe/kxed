//! 多表单工作台页面跨节点重挂恢复测试：
//! 每张表单独立保留记录、版本与草稿保护，且与注册顺序和渲染顺序无关。

use crate::fly::{FlyForm, FlyFormRender, FlyPage, PageBody, PageContract, PageWorkbench};
use crate::sdui::{LivecellRuntime, PageLanguage, Schema, TextInput, Viewer};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

struct DualFormState {
    left_version: AtomicU64,
    right_version: AtomicU64,
    left_note: Mutex<String>,
    right_note: Mutex<String>,
    left_submitted: Mutex<Vec<Value>>,
    right_submitted: Mutex<Vec<Value>>,
    right_version_field: &'static str,
}

impl DualFormState {
    fn new(left_version: u64, right_version: u64, right_version_field: &'static str) -> Arc<Self> {
        Arc::new(Self {
            left_version: AtomicU64::new(left_version),
            right_version: AtomicU64::new(right_version),
            left_note: Mutex::new("left-base".to_owned()),
            right_note: Mutex::new("right-base".to_owned()),
            left_submitted: Mutex::new(Vec::new()),
            right_submitted: Mutex::new(Vec::new()),
            right_version_field,
        })
    }
}

struct DualFormWorkbench {
    state: Arc<DualFormState>,
    register_order: [&'static str; 2],
    render_order: [&'static str; 2],
}

impl PageContract for DualFormWorkbench {
    fn route() -> &'static str {
        "/dual"
    }

    fn localized_label(_: &impl PageLanguage) -> String {
        "双表单".to_owned()
    }

    fn configure(&self, workbench: &mut PageWorkbench<Self>) {
        for key in self.register_order {
            let version_field = if key == "left" {
                "version"
            } else {
                self.state.right_version_field
            };
            let state = self.state.clone();
            let submit_state = self.state.clone();
            workbench.form(
                key,
                FlyForm::scoped(key).version_field(version_field),
                |_, _| Schema::new().component(TextInput::make("note")),
                move |_, _| {
                    if key == "left" {
                        json!({
                            "id": 10,
                            "note": state.left_note.lock().unwrap().clone(),
                            "version": state.left_version.load(Ordering::SeqCst),
                        })
                    } else {
                        json!({
                            "id": 20,
                            "note": state.right_note.lock().unwrap().clone(),
                            version_field: state.right_version.load(Ordering::SeqCst),
                        })
                    }
                },
                move |_, _, data: Value| {
                    let submit_state = submit_state.clone();
                    async move {
                        if key == "left" {
                            let next = submit_state.left_version.fetch_add(1, Ordering::SeqCst) + 1;
                            if let Some(note) = data["note"].as_str() {
                                *submit_state.left_note.lock().unwrap() = note.to_owned();
                            }
                            submit_state.left_submitted.lock().unwrap().push(data);
                            Ok(json!({
                                "id": 10,
                                "note": submit_state.left_note.lock().unwrap().clone(),
                                "version": next,
                            }))
                        } else {
                            let next =
                                submit_state.right_version.fetch_add(1, Ordering::SeqCst) + 1;
                            if let Some(note) = data["note"].as_str() {
                                *submit_state.right_note.lock().unwrap() = note.to_owned();
                            }
                            submit_state.right_submitted.lock().unwrap().push(data);
                            Ok(json!({
                                "id": 20,
                                "note": submit_state.right_note.lock().unwrap().clone(),
                                version_field: next,
                            }))
                        }
                    }
                },
            );
        }
    }

    fn render(&self, body: &mut PageBody<'_>) {
        for key in self.render_order {
            body.form_part(key, FlyFormRender::new());
        }
    }
}

fn runtime_for(
    state: Arc<DualFormState>,
    register_order: [&'static str; 2],
    render_order: [&'static str; 2],
) -> LivecellRuntime {
    let runtime = LivecellRuntime::default();
    runtime.set_recovery_keys(vec![[9; 32]]).unwrap();
    runtime.set_recovery_enabled(true);
    runtime
        .page("/dual", move || {
            FlyPage::new(DualFormWorkbench {
                state: state.clone(),
                register_order,
                render_order,
            })
        })
        .unwrap();
    runtime
}

#[tokio::test]
async fn second_form_rejects_stale_draft_after_cross_runtime_remount() {
    let state = DualFormState::new(1, 1, "version");
    let node_a = runtime_for(state.clone(), ["left", "right"], ["left", "right"]);
    let node_b = runtime_for(state.clone(), ["left", "right"], ["left", "right"]);

    let mut page = node_a.test("/dual", Viewer::anonymous()).await.unwrap();
    page.set("field:right.note", "changed")
        .sync()
        .await
        .unwrap();
    page.set("field:right.note", "draft");

    state.right_version.store(2, Ordering::SeqCst);

    let mut remounted = page.remount_on(&node_b, "/dual").await.unwrap();
    remounted.assert_see("draft");
    remounted.call("$form.right.save", []).await.unwrap();

    assert!(
        state.right_submitted.lock().unwrap().is_empty(),
        "stale draft on second form must be blocked instead of submitted with new version"
    );
}

#[tokio::test]
async fn multi_form_recovery_is_independent_of_register_and_render_order() {
    let orders = [
        (["left", "right"], ["left", "right"]),
        (["right", "left"], ["left", "right"]),
        (["left", "right"], ["right", "left"]),
        (["right", "left"], ["right", "left"]),
    ];

    for (register_order, render_order) in orders {
        let state = DualFormState::new(1, 7, "rev");
        let node_a = runtime_for(state.clone(), register_order, render_order);
        let node_b = runtime_for(state.clone(), register_order, render_order);

        let mut page = node_a.test("/dual", Viewer::anonymous()).await.unwrap();
        page.set("field:left.note", "left-draft")
            .set("field:right.note", "right-draft");

        // 仅右侧记录发生并发更新，左侧记录版本保持不变。
        state.right_version.store(8, Ordering::SeqCst);
        *state.right_note.lock().unwrap() = "right-concurrent".to_owned();

        let mut remounted = page.remount_on(&node_b, "/dual").await.unwrap();
        remounted.assert_see("left-draft").assert_see("right-draft");

        // 右侧草稿保存必须被版本冲突拦截，且草稿不丢失。
        remounted.call("$form.right.save", []).await.unwrap();
        assert!(
            state.right_submitted.lock().unwrap().is_empty(),
            "register={register_order:?} render={render_order:?}: right must reject stale draft"
        );
        remounted
            .assert_see("right-draft")
            .assert_see("changed or deleted by someone else");

        // 左侧未冲突，可携带自身原始版本 1 正常保存，且不影响右侧草稿与冲突拦截状态。
        remounted.call("$form.left.save", []).await.unwrap();
        assert_eq!(
            state.left_submitted.lock().unwrap().as_slice(),
            &[json!({ "note": "left-draft", "version": 1 })],
            "register={register_order:?} render={render_order:?}: left must save with version 1"
        );
        remounted.assert_see("right-draft");

        // 左侧保存完成后，右侧仍处于冲突保护态。
        remounted.call("$form.right.save", []).await.unwrap();
        assert!(
            state.right_submitted.lock().unwrap().is_empty(),
            "register={register_order:?} render={render_order:?}: right must stay blocked after left saves"
        );

        // 右侧显式刷新后加载最新记录（版本 8），随后可正常编辑保存。
        remounted.call("$form.right.reload", []).await.unwrap();
        remounted
            .assert_see("right-concurrent")
            .assert_dont_see("right-draft");
        remounted
            .set("field:right.note", "right-after-reload")
            .call("$form.right.save", [])
            .await
            .unwrap();
        assert_eq!(
            state.right_submitted.lock().unwrap().as_slice(),
            &[json!({ "note": "right-after-reload", "rev": 8 })],
            "register={register_order:?} render={render_order:?}: right must save with reloaded version 8"
        );
    }
}

#[tokio::test]
async fn multi_form_remount_keeps_protection_across_consecutive_failovers() {
    let state = DualFormState::new(1, 1, "version");
    let node_a = runtime_for(state.clone(), ["left", "right"], ["left", "right"]);
    let node_b = runtime_for(state.clone(), ["left", "right"], ["left", "right"]);
    let node_c = runtime_for(state.clone(), ["left", "right"], ["left", "right"]);

    let mut page = node_a.test("/dual", Viewer::anonymous()).await.unwrap();
    page.set("field:right.note", "draft-v1");

    // 第一次重挂时版本未变化，草稿保留且新节点继续签发各表单自己的证明。
    let mut on_b = page.remount_on(&node_b, "/dual").await.unwrap();
    on_b.assert_see("draft-v1");
    on_b.set("field:right.note", "draft-v2");

    // 第二次重挂前右侧版本变为 2，左侧仍为 1。
    state.right_version.store(2, Ordering::SeqCst);
    let mut on_c = on_b.remount_on(&node_c, "/dual").await.unwrap();
    on_c.assert_see("draft-v2");
    on_c.call("$form.right.save", []).await.unwrap();
    assert!(state.right_submitted.lock().unwrap().is_empty());

    on_c.set("field:left.note", "left-ok")
        .call("$form.left.save", [])
        .await
        .unwrap();
    assert_eq!(
        state.left_submitted.lock().unwrap().as_slice(),
        &[json!({ "note": "left-ok", "version": 1 })]
    );
}

#[tokio::test]
async fn forged_cross_scope_recovery_proof_is_rejected() {
    let state = DualFormState::new(1, 1, "version");
    let node_a = runtime_for(state.clone(), ["left", "right"], ["left", "right"]);
    let node_b = runtime_for(state.clone(), ["left", "right"], ["left", "right"]);

    let mut page = node_a.test("/dual", Viewer::anonymous()).await.unwrap();
    // 从 HTML 中提取 left 的证明并冒充为 right 的证明。
    let (_, attr) = page
        .html()
        .split_once(" data-livecell-recovery-proof=\"")
        .expect("page issues recovery proofs");
    let (encoded, _) = attr.split_once('"').expect("closing quote");
    let left_hex = encoded
        .split(',')
        .find_map(|entry| entry.strip_prefix("left="))
        .expect("left proof present")
        .to_owned();
    page.replace_recovery_proof(&format!("left={left_hex},right={left_hex}"));
    page.set("field:right.note", "forged-draft");

    let mut remounted = page.remount_on(&node_b, "/dual").await.unwrap();
    remounted.assert_see("forged-draft");
    remounted.call("$form.right.save", []).await.unwrap();
    assert!(
        state.right_submitted.lock().unwrap().is_empty(),
        "left proof must not authenticate right form even with identical version"
    );
}
