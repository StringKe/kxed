use crate::fly::pages::{FlyPage, PageBody, PageContract};
use crate::fly::resource::OperationPreview;
use crate::fly::{
    ActionScope, ActionTarget, ListPage, ResourceAccess, ResourceAction, ResourceContract,
    ResourceError, ResourceRoutes,
};
use crate::sdui::actions::modal_open_field;
use crate::sdui::fields::TextInput;
use crate::sdui::table::RecordPage;
use crate::sdui::{Color, LivecellRuntime, PageLanguage, Schema, TableQuery, Viewer, modal_field};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

#[derive(Clone, Default)]
struct PreviewContract {
    preview_calls: Arc<Mutex<Vec<(String, Value)>>>,
    run_calls: Arc<Mutex<Vec<(String, Value)>>>,
    skip_preview: Arc<Mutex<bool>>,
    next_run_error: Arc<Mutex<Option<ResourceError>>>,
}

impl ResourceContract for PreviewContract {
    type Record = Value;
    type Id = u64;

    fn label() -> String {
        "Release".to_owned()
    }

    fn form() -> Schema {
        Schema::new().component(TextInput::make("title"))
    }

    async fn access(&self, _: &Viewer, _: Option<&u64>) -> Result<ResourceAccess, ResourceError> {
        Ok(ResourceAccess::all())
    }

    async fn list(&self, _: &Viewer, _: &TableQuery) -> Result<RecordPage, ResourceError> {
        Ok(RecordPage::new(Vec::new()))
    }

    async fn find(&self, _: &Viewer, _: &u64) -> Result<Value, ResourceError> {
        Ok(json!({"id": 1, "title": "v1"}))
    }

    fn actions(&self) -> Vec<ResourceAction> {
        vec![
            ResourceAction::page("deploy")
                .configure(|a| {
                    a.label("发布")
                        .modal_heading("发布到生产")
                        .modal_schema(Schema::new().component(TextInput::make("note").required()))
                })
                .with_preview()
                .preview_submit_label("预览影响")
                .preview_confirm_label("确认发布"),
        ]
    }

    async fn authorize_action(
        &self,
        _: &Viewer,
        _: &str,
        _: Option<&u64>,
    ) -> Result<bool, ResourceError> {
        Ok(true)
    }

    async fn preview_action(
        &self,
        _: &Viewer,
        action: &str,
        _: &ActionTarget<u64>,
        data: &Value,
    ) -> Result<Option<OperationPreview>, ResourceError> {
        self.preview_calls
            .lock()
            .unwrap()
            .push((action.to_owned(), data.clone()));
        if *self.skip_preview.lock().unwrap() {
            return Ok(None);
        }
        Ok(Some(
            OperationPreview::new(format!(
                "将发布备注：{}",
                data["note"].as_str().unwrap_or("")
            ))
            .title("发布影响预览")
            .affected_count(3)
            .detail("影响 3 个节点")
            .color(Color::Danger)
            .confirm_label("立即上线"),
        ))
    }

    async fn run_action(
        &self,
        _: &Viewer,
        action: &str,
        _: &ActionTarget<u64>,
        data: &Value,
    ) -> Result<(), ResourceError> {
        self.run_calls
            .lock()
            .unwrap()
            .push((action.to_owned(), data.clone()));
        if let Some(err) = self.next_run_error.lock().unwrap().take() {
            return Err(err);
        }
        Ok(())
    }
}

#[tokio::test]
async fn resource_action_two_step_preview_back_confirm_forged_and_direct_passthrough() {
    let contract = PreviewContract::default();
    let runtime = LivecellRuntime::default();
    let c = contract.clone();
    runtime
        .page("/releases", move || {
            ListPage::with_routes(c.clone(), ResourceRoutes::new("releases"))
        })
        .unwrap();
    let mut page = runtime
        .test("/releases", Viewer::anonymous())
        .await
        .unwrap();

    let key = "$resource.action.deploy";
    let open_field = format!("field:{}", modal_open_field(key));
    let note_field = format!("field:{}", modal_field(key, "note"));

    // 打开弹窗，确认 Step 1 绑定到 .preview 事件。
    page.set(&open_field, true).sync().await.unwrap();
    let step1_html = page.html();
    assert!(
        step1_html.contains("data-livecell-click=\"$resource.action.deploy.preview\""),
        "{step1_html}"
    );
    assert!(step1_html.contains("预览影响"), "{step1_html}");

    // 直接伪造 Step 2 调用（未经过 Step 1 预览）必须被拒绝。
    page.call("$resource.action.deploy", []).await.unwrap();
    assert!(contract.run_calls.lock().unwrap().is_empty());

    // Step 1：填表单并提交预览 -> 展示摘要卡片，不关窗，不执行 run_action。
    page.set(&note_field, "hotfix-42").sync().await.unwrap();
    page.call("$resource.action.deploy.preview", [])
        .await
        .unwrap();
    assert_eq!(contract.preview_calls.lock().unwrap().len(), 1);
    assert!(contract.run_calls.lock().unwrap().is_empty());
    let step2_html = page.html();
    assert!(
        step2_html.contains("data-kxed-preview-pending=\"true\""),
        "{step2_html}"
    );
    assert!(step2_html.contains("发布影响预览"), "{step2_html}");
    assert!(step2_html.contains("将发布备注：hotfix-42"), "{step2_html}");
    assert!(step2_html.contains("影响 3 个节点"), "{step2_html}");
    assert!(step2_html.contains("立即上线"), "{step2_html}");
    assert!(
        step2_html.contains("data-livecell-click=\"$resource.action.deploy.preview_back\""),
        "{step2_html}"
    );

    // 点「返回修改」清空预览态但保留表单输入。
    page.call("$resource.action.deploy.preview_back", [])
        .await
        .unwrap();
    let back_html = page.html();
    assert!(
        !back_html.contains("data-kxed-preview-pending"),
        "{back_html}"
    );
    assert!(back_html.contains("hotfix-42"), "{back_html}");

    // 再次 Step 1 -> Step 2 确认执行 -> 执行 run_action 并关闭弹窗。
    page.call("$resource.action.deploy.preview", [])
        .await
        .unwrap();
    page.call("$resource.action.deploy", []).await.unwrap();
    let runs = contract.run_calls.lock().unwrap().clone();
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].0, "deploy");
    assert_eq!(runs[0].1["note"], json!("hotfix-42"));
    assert!(!page.html().contains("kxed-modal-panel"));

    // preview_action 返回 None 时仍挂起确认框，确认前零写，确认后再执行并关闭弹窗。
    *contract.skip_preview.lock().unwrap() = true;
    page.set(&open_field, true).sync().await.unwrap();
    page.set(&note_field, "none-preview-run")
        .sync()
        .await
        .unwrap();
    page.call("$resource.action.deploy.preview", [])
        .await
        .unwrap();
    assert_eq!(
        contract.run_calls.lock().unwrap().len(),
        1,
        "preview_action 返回 None 时确认前不得执行写操作"
    );
    let fallback_html = page.html();
    assert!(
        fallback_html.contains("data-kxed-preview-pending=\"true\""),
        "{fallback_html}"
    );
    assert!(
        fallback_html.contains("No preview details available"),
        "{fallback_html}"
    );
    page.call("$resource.action.deploy", []).await.unwrap();
    assert_eq!(contract.run_calls.lock().unwrap().len(), 2);
    assert_eq!(
        contract.run_calls.lock().unwrap()[1].1["note"],
        json!("none-preview-run")
    );
    assert!(!page.html().contains("kxed-modal-panel"));
}

#[derive(Clone, Default)]
struct PreviewFlyPage {
    runs: Arc<Mutex<Vec<Value>>>,
    skip_preview: Arc<Mutex<bool>>,
}

impl PageContract for PreviewFlyPage {
    fn route() -> &'static str {
        "preview-demo"
    }

    fn localized_label(_: &impl PageLanguage) -> String {
        "Preview Demo".to_owned()
    }

    fn actions(&self) -> Vec<ResourceAction> {
        vec![
            ResourceAction::new("purge", ActionScope::Page)
                .configure(|a| {
                    a.label("清理")
                        .modal_schema(Schema::new().component(TextInput::make("reason").required()))
                })
                .with_preview(),
        ]
    }

    async fn preview_action(
        &self,
        _: &Viewer,
        _: &str,
        data: &Value,
    ) -> Result<Option<OperationPreview>, ResourceError> {
        if *self.skip_preview.lock().unwrap() {
            return Ok(None);
        }
        Ok(Some(
            OperationPreview::new(format!(
                "清理原因：{}",
                data["reason"].as_str().unwrap_or("")
            ))
            .affected_count(5),
        ))
    }

    async fn run_action(
        &mut self,
        _: &str,
        data: &Value,
        _: &mut crate::sdui::EventCtx<'_>,
    ) -> Result<(), ResourceError> {
        self.runs.lock().unwrap().push(data.clone());
        Ok(())
    }

    fn render(&self, _: &mut PageBody<'_>) {}
}

#[tokio::test]
async fn fly_page_actions_support_two_step_preview_and_reject_forged_step2() {
    let inner = PreviewFlyPage::default();
    let runs = inner.runs.clone();
    let runtime = LivecellRuntime::default();
    let i = inner.clone();
    runtime
        .page("/preview-demo", move || FlyPage::new(i.clone()))
        .unwrap();
    let mut page = runtime
        .test("/preview-demo", Viewer::anonymous())
        .await
        .unwrap();

    let key = "$resource.action.purge";
    let open_field = format!("field:{}", modal_open_field(key));
    let reason_field = format!("field:{}", modal_field(key, "reason"));

    page.set(&open_field, true).sync().await.unwrap();
    // 伪造 Step 2 被拒绝。
    page.call("$resource.action.purge", []).await.unwrap();
    assert!(runs.lock().unwrap().is_empty());

    // Step 1 预览 -> Step 2 确认执行。
    page.set(&reason_field, "expired").sync().await.unwrap();
    page.call("$resource.action.purge.preview", [])
        .await
        .unwrap();
    assert!(page.html().contains("清理原因：expired"));
    assert!(runs.lock().unwrap().is_empty());

    page.call("$resource.action.purge", []).await.unwrap();
    assert_eq!(runs.lock().unwrap().len(), 1);
    assert_eq!(runs.lock().unwrap()[0]["reason"], json!("expired"));

    // 页头动作 preview_action 返回 None 时，确认前同样零写并展示兜底确认框。
    *inner.skip_preview.lock().unwrap() = true;
    page.set(&open_field, true).sync().await.unwrap();
    page.set(&reason_field, "none-preview")
        .sync()
        .await
        .unwrap();
    page.call("$resource.action.purge.preview", [])
        .await
        .unwrap();
    assert_eq!(runs.lock().unwrap().len(), 1);
    assert!(page.html().contains("data-kxed-preview-pending=\"true\""));
    assert!(page.html().contains("No preview details available"));
    page.call("$resource.action.purge", []).await.unwrap();
    assert_eq!(runs.lock().unwrap().len(), 2);
    assert_eq!(runs.lock().unwrap()[1]["reason"], json!("none-preview"));
}

#[tokio::test]
async fn closing_preview_modal_clears_server_preview_and_confirm_state() {
    let contract = PreviewContract::default();
    let runtime = LivecellRuntime::default();
    let c = contract.clone();
    runtime
        .page("/releases", move || {
            ListPage::with_routes(c.clone(), ResourceRoutes::new("releases"))
        })
        .unwrap();
    let mut page = runtime
        .test("/releases", Viewer::anonymous())
        .await
        .unwrap();

    let key = "$resource.action.deploy";
    let open_field = format!("field:{}", modal_open_field(key));
    let note_field = format!("field:{}", modal_field(key, "note"));

    page.set(&open_field, true).sync().await.unwrap();
    page.set(&note_field, "hotfix-99").sync().await.unwrap();
    page.call("$resource.action.deploy.preview", [])
        .await
        .unwrap();
    assert!(page.html().contains("data-kxed-preview-pending=\"true\""));

    // 模拟点 X / 按 Esc / 取消 关闭弹窗
    page.set(&open_field, false).sync().await.unwrap();

    // 关闭后直接伪造 Step 2 必须被拒绝
    page.call("$resource.action.deploy", []).await.unwrap();
    assert!(
        contract.run_calls.lock().unwrap().is_empty(),
        "closing preview modal must invalidate pending preview on server"
    );

    // 重新打开弹窗应回到第 1 步，而不是继续展示旧预览卡
    page.set(&open_field, true).sync().await.unwrap();
    let reopened_html = page.html();
    assert!(
        !reopened_html.contains("data-kxed-preview-pending"),
        "reopening modal after close must not show stale preview: {reopened_html}"
    );
    assert!(
        reopened_html.contains("data-livecell-click=\"$resource.action.deploy.preview\""),
        "reopening modal after close must require previewing again: {reopened_html}"
    );
}

#[tokio::test]
async fn fly_page_closing_preview_modal_clears_server_preview_and_confirm_state() {
    let inner = PreviewFlyPage::default();
    let runs = inner.runs.clone();
    let runtime = LivecellRuntime::default();
    let i = inner.clone();
    runtime
        .page("/preview-demo", move || FlyPage::new(i.clone()))
        .unwrap();
    let mut page = runtime
        .test("/preview-demo", Viewer::anonymous())
        .await
        .unwrap();

    let key = "$resource.action.purge";
    let open_field = format!("field:{}", modal_open_field(key));
    let reason_field = format!("field:{}", modal_field(key, "reason"));

    page.set(&open_field, true).sync().await.unwrap();
    page.set(&reason_field, "stale").sync().await.unwrap();
    page.call("$resource.action.purge.preview", [])
        .await
        .unwrap();
    assert!(page.html().contains("data-kxed-preview-pending=\"true\""));

    page.set(&open_field, false).sync().await.unwrap();
    page.call("$resource.action.purge", []).await.unwrap();
    assert!(runs.lock().unwrap().is_empty());

    page.set(&open_field, true).sync().await.unwrap();
    let reopened = page.html();
    assert!(
        !reopened.contains("data-kxed-preview-pending"),
        "{reopened}"
    );
    assert!(
        reopened.contains("data-livecell-click=\"$resource.action.purge.preview\""),
        "{reopened}"
    );
}

#[tokio::test]
async fn preview_confirm_error_and_field_error_render_on_preview_card() {
    let contract = PreviewContract::default();
    let runtime = LivecellRuntime::default();
    let c = contract.clone();
    runtime
        .page("/releases", move || {
            ListPage::with_routes(c.clone(), ResourceRoutes::new("releases"))
        })
        .unwrap();
    let mut page = runtime
        .test("/releases", Viewer::anonymous())
        .await
        .unwrap();

    let key = "$resource.action.deploy";
    let open_field = format!("field:{}", modal_open_field(key));
    let note_field = format!("field:{}", modal_field(key, "note"));

    page.set(&open_field, true).sync().await.unwrap();
    page.set(&note_field, "bad-note").sync().await.unwrap();
    page.call("$resource.action.deploy.preview", [])
        .await
        .unwrap();
    assert!(page.html().contains("data-kxed-preview-pending=\"true\""));

    // 1. 普通业务错误在预览卡上可见
    *contract.next_run_error.lock().unwrap() = Some(ResourceError::invalid("目标节点已锁"));
    page.call("$resource.action.deploy", []).await.unwrap();
    let err_html = page.html();
    assert!(
        err_html.contains("data-kxed-preview-pending=\"true\""),
        "{err_html}"
    );
    assert!(err_html.contains("role=\"alert\""), "{err_html}");
    assert!(err_html.contains("目标节点已锁"), "{err_html}");

    // 2. 字段级错误同样在预览卡上可见
    *contract.next_run_error.lock().unwrap() =
        Some(ResourceError::invalid("备注含禁用词").on_field("note"));
    page.call("$resource.action.deploy", []).await.unwrap();
    let field_err_html = page.html();
    assert!(
        field_err_html.contains("data-kxed-preview-pending=\"true\""),
        "{field_err_html}"
    );
    assert!(
        field_err_html.contains("role=\"alert\""),
        "{field_err_html}"
    );
    assert!(field_err_html.contains("note"), "{field_err_html}");
    assert!(field_err_html.contains("备注含禁用词"), "{field_err_html}");
}
