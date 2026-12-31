use crate::LiveTest;
use crate::fly::parts::{
    ACTION_FORM_SAVE, ACTION_SAVE_CANCEL_CONFIRM, ACTION_SAVE_CONFIRM, FlyForm, FlyFormOutcome,
    FlyFormRender, FormConfirm,
};
use crate::fly::{
    ACTION_SAVE, CreatePage, EditPage, ResourceAccess, ResourceContract, ResourceError,
    ResourceRoutes,
};
use crate::sdui::fields::TextInput;
use crate::sdui::table::RecordPage;
use crate::sdui::{
    Color, ComponentEvent, EventCtx, LiveComponent, LiveResult, LivecellRuntime, MountCtx,
    RenderCtx, RenderSsr, Schema, TableQuery, Viewer,
};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

#[derive(Clone)]
struct ConfirmResource {
    record: Arc<Mutex<Value>>,
    creates: Arc<Mutex<Vec<Value>>>,
    updates: Arc<Mutex<Vec<Value>>>,
}

impl ConfirmResource {
    fn new(title: &str, version: i64) -> Self {
        Self {
            record: Arc::new(Mutex::new(json!({
                "id": 1,
                "title": title,
                "version": version,
            }))),
            creates: Arc::new(Mutex::new(Vec::new())),
            updates: Arc::new(Mutex::new(Vec::new())),
        }
    }
}

impl ResourceContract for ConfirmResource {
    type Record = Value;
    type Id = u64;

    fn label() -> String {
        "Site".to_owned()
    }

    fn version_field() -> Option<&'static str> {
        Some("version")
    }

    fn form() -> Schema {
        Schema::new().component(TextInput::make("title").required())
    }

    async fn access(&self, _: &Viewer, _: Option<&u64>) -> Result<ResourceAccess, ResourceError> {
        Ok(ResourceAccess::all())
    }

    async fn list(&self, _: &Viewer, _: &TableQuery) -> Result<RecordPage, ResourceError> {
        Ok(RecordPage::new(Vec::new()))
    }

    async fn find(&self, _: &Viewer, _: &u64) -> Result<Value, ResourceError> {
        Ok(self.record.lock().unwrap().clone())
    }

    async fn create(&self, _: &Viewer, data: &Value) -> Result<u64, ResourceError> {
        self.creates.lock().unwrap().push(data.clone());
        Ok(1)
    }

    async fn update(&self, _: &Viewer, _: &u64, data: &Value) -> Result<(), ResourceError> {
        let mut current = self.record.lock().unwrap();
        if data.get("version") != current.get("version") {
            return Err(ResourceError::version_conflict());
        }
        self.updates.lock().unwrap().push(data.clone());
        current["title"] = data["title"].clone();
        current["version"] = json!(current["version"].as_i64().unwrap_or(1) + 1);
        Ok(())
    }

    async fn confirm_create(
        &self,
        _: &Viewer,
        data: &Value,
    ) -> Result<Option<FormConfirm>, ResourceError> {
        if data.get("title").and_then(Value::as_str) == Some("risky") {
            return Ok(Some(
                FormConfirm::new("确认创建高危站点？")
                    .description("该名称会触发额外校验")
                    .detail("名称：risky")
                    .danger()
                    .confirm_label("确认创建"),
            ));
        }
        if data.get("title").and_then(Value::as_str) == Some("public") {
            return Ok(Some(
                FormConfirm::new("现在发布？")
                    .description("发布后访客马上能看到")
                    .confirm_label("发布"),
            ));
        }
        Ok(None)
    }

    async fn confirm_update(
        &self,
        _: &Viewer,
        _: &u64,
        current: &Value,
        data: &Value,
    ) -> Result<Option<FormConfirm>, ResourceError> {
        let old = current.get("title").and_then(Value::as_str).unwrap_or("");
        let new = data.get("title").and_then(Value::as_str).unwrap_or("");
        if new.starts_with("prod-") {
            return Ok(Some(
                FormConfirm::new("确认修改生产配置？")
                    .description("将立即影响线上流量")
                    .detail(format!("标题：{old} -> {new}"))
                    .color(Color::Danger)
                    .confirm_label("确认保存"),
            ));
        }
        Ok(None)
    }
}

#[tokio::test]
async fn edit_page_form_confirm_flow_cancel_field_change_and_optimistic_lock() {
    let resource = ConfirmResource::new("staging", 1);
    let runtime = LivecellRuntime::default();
    let r = resource.clone();
    runtime
        .page("/sites/{id}/edit", move || {
            EditPage::with_routes(r.clone(), ResourceRoutes::new("sites"))
        })
        .unwrap();
    let mut page = runtime
        .test("/sites/1/edit", Viewer::anonymous())
        .await
        .unwrap();

    // 返回 None 时直接保存，不弹确认框。
    page.set("field:title", "dev-site").sync().await.unwrap();
    page.call(ACTION_SAVE, []).await.unwrap();
    assert!(!page.html().contains("data-kxed-form-confirm"));
    assert_eq!(resource.updates.lock().unwrap().len(), 1);

    // 返回 Some 时挂起确认弹窗，不写库。
    page.set("field:title", "prod-main").sync().await.unwrap();
    page.call(ACTION_SAVE, []).await.unwrap();
    let html = page.html();
    assert!(html.contains("data-kxed-form-confirm=\"true\""), "{html}");
    assert!(html.contains("x-data=\"kxedFormConfirm()\""), "{html}");
    assert!(html.contains("x-ref=\"formConfirmCancel\""), "{html}");
    assert!(html.contains("确认修改生产配置？"), "{html}");
    assert!(html.contains("标题：dev-site -&gt; prod-main"), "{html}");
    assert_eq!(resource.updates.lock().unwrap().len(), 1);

    // 点取消清空确认态，不写库。
    page.call(ACTION_SAVE_CANCEL_CONFIRM, []).await.unwrap();
    assert!(!page.html().contains("data-kxed-form-confirm"));
    assert_eq!(resource.updates.lock().unwrap().len(), 1);

    // 再次触发确认后，修改任意字段自动清空确认态。
    page.call(ACTION_SAVE, []).await.unwrap();
    assert!(page.html().contains("data-kxed-form-confirm=\"true\""));
    page.set("field:title", "prod-next").sync().await.unwrap();
    assert!(!page.html().contains("data-kxed-form-confirm"));

    // 再次保存挂起，点确认真正写库且遵守乐观锁版本。
    page.call(ACTION_SAVE, []).await.unwrap();
    assert!(page.html().contains("data-kxed-form-confirm=\"true\""));
    page.call(ACTION_SAVE_CONFIRM, []).await.unwrap();
    assert!(!page.html().contains("data-kxed-form-confirm"));
    let updates = resource.updates.lock().unwrap();
    assert_eq!(updates.len(), 2);
    assert_eq!(updates[1]["title"], json!("prod-next"));
    assert_eq!(updates[1]["version"], json!(2));
}

#[tokio::test]
async fn create_page_form_confirm_holds_and_commits_on_confirm() {
    let resource = ConfirmResource::new("init", 1);
    let runtime = LivecellRuntime::default();
    let r = resource.clone();
    runtime
        .page("/sites/create", move || {
            CreatePage::with_routes(r.clone(), ResourceRoutes::new("sites"))
        })
        .unwrap();
    let mut page = runtime
        .test("/sites/create", Viewer::anonymous())
        .await
        .unwrap();

    page.set("field:title", "risky").sync().await.unwrap();
    page.call(ACTION_SAVE, []).await.unwrap();
    assert!(page.html().contains("确认创建高危站点？"));
    assert!(resource.creates.lock().unwrap().is_empty());

    page.call(ACTION_SAVE_CONFIRM, []).await.unwrap();
    assert_eq!(resource.creates.lock().unwrap().len(), 1);
    assert_eq!(resource.creates.lock().unwrap()[0]["title"], json!("risky"));
}

/// 只有标题和说明的确认是提交按钮旁的气泡，紧跟在提交按钮后面，确认键主色；带明细或危险的仍是弹窗。
#[tokio::test]
async fn a_plain_form_confirm_is_a_bubble_next_to_the_submit_button() {
    let resource = ConfirmResource::new("init", 1);
    let runtime = LivecellRuntime::default();
    let r = resource.clone();
    runtime
        .page("/sites/create", move || {
            CreatePage::with_routes(r.clone(), ResourceRoutes::new("sites"))
        })
        .unwrap();
    let mut page = runtime
        .test("/sites/create", Viewer::anonymous())
        .await
        .unwrap();

    page.set("field:title", "public").sync().await.unwrap();
    page.call(ACTION_SAVE, []).await.unwrap();
    let html = crate::fly::strip_kx_anchors(page.html());
    assert!(!html.contains("kxed-modal-panel"), "{html}");
    let submit = html
        .find("data-livecell-validate=\"true\"")
        .expect("submit button");
    let after_submit = &html[submit..];
    let (_, next) = after_submit
        .split_once("</button>")
        .expect("submit button end");
    assert!(
        next.trim_start()
            .starts_with("<div class=\"kxed-form-confirm-bubble\""),
        "{html}"
    );
    assert!(next.contains("role=\"alertdialog\""), "{html}");
    assert!(next.contains("现在发布？") && next.contains("发布后访客马上能看到"));
    assert!(next.contains("x-ref=\"formConfirmCancel\""), "{html}");
    crate::sdui::csp_subset::assert_csp_subset(page.html());
    assert!(resource.creates.lock().unwrap().is_empty());

    page.call(ACTION_SAVE_CANCEL_CONFIRM, []).await.unwrap();
    assert!(!page.html().contains("data-kxed-form-confirm"));

    page.call(ACTION_SAVE, []).await.unwrap();
    page.call(ACTION_SAVE_CONFIRM, []).await.unwrap();
    assert_eq!(resource.creates.lock().unwrap().len(), 1);

    let runtime = LivecellRuntime::default();
    let page = pending_create(&runtime, &resource).await;
    assert!(page.html().contains("kxed-modal-panel"));
    assert!(!page.html().contains("kxed-form-confirm-bubble"));
}

fn expired_notice() -> String {
    crate::fly::i18n::text(
        &crate::sdui::Language::default(),
        "fly-confirm-expired",
        &[],
    )
}

async fn pending_edit<'a>(
    runtime: &'a LivecellRuntime,
    resource: &ConfirmResource,
) -> LiveTest<'a> {
    let r = resource.clone();
    runtime
        .page("/sites/{id}/edit", move || {
            EditPage::with_routes(r.clone(), ResourceRoutes::new("sites"))
        })
        .unwrap();
    let mut page = runtime
        .test("/sites/1/edit", Viewer::anonymous())
        .await
        .unwrap();
    page.set("field:title", "prod-main").sync().await.unwrap();
    page.call(ACTION_SAVE, []).await.unwrap();
    assert!(page.html().contains("data-kxed-form-confirm=\"true\""));
    page
}

async fn pending_create<'a>(
    runtime: &'a LivecellRuntime,
    resource: &ConfirmResource,
) -> LiveTest<'a> {
    let r = resource.clone();
    runtime
        .page("/sites/create", move || {
            CreatePage::with_routes(r.clone(), ResourceRoutes::new("sites"))
        })
        .unwrap();
    let mut page = runtime
        .test("/sites/create", Viewer::anonymous())
        .await
        .unwrap();
    page.set("field:title", "risky").sync().await.unwrap();
    page.call(ACTION_SAVE, []).await.unwrap();
    assert!(page.html().contains("data-kxed-form-confirm=\"true\""));
    page
}

#[tokio::test]
async fn edit_page_confirm_with_unchanged_update_still_saves() {
    let resource = ConfirmResource::new("staging", 1);
    let runtime = LivecellRuntime::default();
    let mut page = pending_edit(&runtime, &resource).await;
    page.set("field:title", "prod-main");
    page.call(ACTION_SAVE_CONFIRM, []).await.unwrap();
    let updates = resource.updates.lock().unwrap();
    assert_eq!(updates.len(), 1);
    assert_eq!(updates[0]["title"], json!("prod-main"));
}

#[tokio::test]
async fn edit_page_confirm_after_value_change_writes_nothing_and_says_so() {
    let resource = ConfirmResource::new("staging", 1);
    let runtime = LivecellRuntime::default();
    let mut page = pending_edit(&runtime, &resource).await;
    page.set("field:title", "prod-next");
    page.call(ACTION_SAVE_CONFIRM, []).await.unwrap();
    assert!(resource.updates.lock().unwrap().is_empty());
    assert!(!page.html().contains("data-kxed-form-confirm"));
    assert!(page.html().contains(&expired_notice()), "{}", page.html());
}

#[tokio::test]
async fn create_page_confirm_with_unchanged_update_still_creates() {
    let resource = ConfirmResource::new("init", 1);
    let runtime = LivecellRuntime::default();
    let mut page = pending_create(&runtime, &resource).await;
    page.set("field:title", "risky");
    page.call(ACTION_SAVE_CONFIRM, []).await.unwrap();
    let creates = resource.creates.lock().unwrap();
    assert_eq!(creates.len(), 1);
    assert_eq!(creates[0]["title"], json!("risky"));
}

#[tokio::test]
async fn create_page_confirm_after_value_change_writes_nothing_and_says_so() {
    let resource = ConfirmResource::new("init", 1);
    let runtime = LivecellRuntime::default();
    let mut page = pending_create(&runtime, &resource).await;
    page.set("field:title", "risky-next");
    page.call(ACTION_SAVE_CONFIRM, []).await.unwrap();
    assert!(resource.creates.lock().unwrap().is_empty());
    assert!(!page.html().contains("data-kxed-form-confirm"));
    assert!(page.html().contains(&expired_notice()), "{}", page.html());
}

struct FlyConfirmPage {
    form: FlyForm,
    saved: Arc<Mutex<Vec<Value>>>,
}

impl FlyConfirmPage {
    fn schema() -> Schema {
        Schema::new().component(TextInput::make("title").required())
    }
}

impl LiveComponent for FlyConfirmPage {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        self.form
            .load(ctx, &Self::schema(), json!({"title": "init"}))
            .await
            .map_err(crate::LiveError::from)
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        if self.form.handle_event(&event, ctx).is_some() {
            return Ok(());
        }
        if self.form.is_cancel_confirm_event(&event) {
            self.form.cancel_confirm();
            return Ok(());
        }
        let saved = self.saved.clone();
        if self.form.is_submit_event(&event) {
            let outcome = self
                .form
                .save_and_reload_with_confirm(
                    &Self::schema(),
                    ctx,
                    |data| {
                        let needs = data["title"] == json!("danger");
                        async move {
                            Ok(needs.then(|| FormConfirm::new("确认保存高危设置？").danger()))
                        }
                    },
                    |data| {
                        let saved = saved.clone();
                        async move {
                            saved.lock().unwrap().push(data);
                            Ok(())
                        }
                    },
                    || async { Ok(json!({"title": "danger"})) },
                )
                .await;
            assert!(matches!(
                outcome,
                FlyFormOutcome::PendingConfirm | FlyFormOutcome::Saved
            ));
            return Ok(());
        }
        if self.form.is_confirm_event(&event) {
            let outcome = self
                .form
                .confirm_save_and_reload(
                    &Self::schema(),
                    ctx,
                    |data| {
                        let saved = saved.clone();
                        async move {
                            saved.lock().unwrap().push(data);
                            Ok(())
                        }
                    },
                    || async { Ok(json!({"title": "danger"})) },
                )
                .await;
            assert!(matches!(
                outcome,
                FlyFormOutcome::Saved | FlyFormOutcome::Failed
            ));
        }
        Ok(())
    }

    fn render<'a>(&'a self, ctx: RenderCtx<'a>) -> impl RenderSsr + 'a {
        self.form.render(ctx, Self::schema(), FlyFormRender::new())
    }

    fn schema_state(&self) -> Value {
        self.form.state()
    }
}

#[tokio::test]
async fn fly_form_confirm_helpers_suspend_and_commit() {
    let saved = Arc::new(Mutex::new(Vec::new()));
    let runtime = LivecellRuntime::default();
    let s = saved.clone();
    runtime
        .page("/fly-confirm", move || FlyConfirmPage {
            form: FlyForm::new(),
            saved: s.clone(),
        })
        .unwrap();
    let mut page = runtime
        .test("/fly-confirm", Viewer::anonymous())
        .await
        .unwrap();

    page.set("field:title", "danger").sync().await.unwrap();
    page.call(ACTION_FORM_SAVE, []).await.unwrap();
    assert!(page.html().contains("确认保存高危设置？"));
    assert!(saved.lock().unwrap().is_empty());

    page.call(ACTION_SAVE_CONFIRM, []).await.unwrap();
    assert!(!page.html().contains("data-kxed-form-confirm"));
    assert_eq!(saved.lock().unwrap().len(), 1);

    // 确认之前值变了：旧内容不写入，表单错给出提示。
    page.call(ACTION_FORM_SAVE, []).await.unwrap();
    page.set("field:title", "safe");
    page.call(ACTION_SAVE_CONFIRM, []).await.unwrap();
    assert_eq!(saved.lock().unwrap().len(), 1);
    assert!(page.html().contains(&expired_notice()), "{}", page.html());
}
