use crate::fly::ResourceError;
use crate::fly::panel::PanelDefaults;
use crate::fly::panel::defaults::scope_async;
use crate::fly::parts::{
    ACTION_FORM_RELOAD, ACTION_FORM_SAVE, FlyForm, FlyFormOutcome, FlyFormRender,
    FlyFormSubmitRejection, merge_schema_states,
};
use crate::sdui::fields::{Select, SelectOption, TextInput};
use crate::sdui::{
    Button, ComponentEvent, Effect, EventCtx, LiveComponent, LiveResult, LivecellRuntime, MountCtx,
    RenderCtx, RenderSsr, RenderSsrExt, Schema, Section, Viewer,
};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

#[derive(Clone)]
struct SettingsStore {
    state: Arc<Mutex<Value>>,
    fail_reload: Arc<Mutex<bool>>,
    save_calls: Arc<Mutex<usize>>,
    next_error: Arc<Mutex<Option<ResourceError>>>,
    server_suffix: Arc<Mutex<Option<String>>>,
}

impl SettingsStore {
    fn new(title: &str, version: i64) -> Self {
        Self {
            state: Arc::new(Mutex::new(json!({
                "title": title,
                "region": "us",
                "version": version,
            }))),
            fail_reload: Arc::new(Mutex::new(false)),
            save_calls: Arc::new(Mutex::new(0)),
            next_error: Arc::new(Mutex::new(None)),
            server_suffix: Arc::new(Mutex::new(None)),
        }
    }

    fn current(&self) -> Value {
        self.state.lock().unwrap().clone()
    }

    fn save_count(&self) -> usize {
        *self.save_calls.lock().unwrap()
    }
}

struct SettingsPage {
    store: SettingsStore,
    form: FlyForm,
    read_only: bool,
}

impl SettingsPage {
    fn schema() -> Schema {
        Schema::new()
            .component(TextInput::make("title").required())
            .component(Select::make("region").options_async(|_| async {
                Ok(vec![
                    SelectOption::new("us", "United States"),
                    SelectOption::new("in", "India"),
                ])
            }))
    }
}

impl LiveComponent for SettingsPage {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        let initial = self.store.current();
        self.form
            .load(ctx, &Self::schema(), initial)
            .await
            .map_err(crate::LiveError::from)
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        if self.form.handle_event(&event, ctx).is_some() {
            return Ok(());
        }
        if self.form.is_reload_event(&event) {
            let reloaded = if *self.store.fail_reload.lock().unwrap() {
                Err(ResourceError::failed("reload still down"))
            } else {
                Ok(self.store.current())
            };
            self.form.finish_reload(ctx, reloaded);
            return Ok(());
        }
        if self.form.is_submit_event(&event) {
            let store = self.store.clone();
            let store_reload = self.store.clone();
            let _ = self
                .form
                .save_and_reload(
                    &Self::schema(),
                    ctx,
                    |data| async move {
                        *store.save_calls.lock().unwrap() += 1;
                        if let Some(err) = store.next_error.lock().unwrap().take() {
                            return Err(err);
                        }
                        let mut cur = store.state.lock().unwrap();
                        if data["version"] != cur["version"] {
                            return Err(ResourceError::version_conflict());
                        }
                        let mut title = data["title"].as_str().unwrap_or_default().to_owned();
                        if let Some(suffix) = store.server_suffix.lock().unwrap().as_deref() {
                            title.push_str(suffix);
                        }
                        let next_ver = cur["version"].as_i64().unwrap_or(0) + 1;
                        *cur = json!({
                            "title": title,
                            "region": data["region"].clone(),
                            "version": next_ver,
                        });
                        Ok(())
                    },
                    || async move {
                        if *store_reload.fail_reload.lock().unwrap() {
                            return Err(ResourceError::failed("db read timeout"));
                        }
                        Ok(store_reload.current())
                    },
                )
                .await;
        }
        Ok(())
    }

    fn render<'a>(&'a self, ctx: RenderCtx<'a>) -> impl RenderSsr + 'a {
        self.form.render(
            ctx,
            Self::schema(),
            FlyFormRender::new()
                .with_read_only(self.read_only)
                .extra_action(Button::make("Reset").action("reset")),
        )
    }

    fn schema_state(&self) -> Value {
        self.form.state()
    }
}

#[tokio::test]
async fn fly_form_loads_async_options_tracks_dirty_trims_and_handles_optimistic_lock() {
    let store = SettingsStore::new("Brand", 1);
    let runtime = LivecellRuntime::default();
    runtime.set_recovery_keys(vec![[7; 32]]).unwrap();
    runtime.set_recovery_enabled(true);
    let s = store.clone();
    runtime
        .page("/settings", move || SettingsPage {
            store: s.clone(),
            form: FlyForm::new()
                .version_field("version")
                .upload_page("portal-settings", None),
            read_only: false,
        })
        .unwrap();

    let defaults = PanelDefaults::new().trim_text_inputs();
    scope_async(defaults, async {
        let mut page = runtime
            .test("/settings", Viewer::anonymous())
            .await
            .unwrap();
        // 异步选项已预加载，无强制取消按钮，包含附加 footer 按钮与离开确认标记。
        page.assert_see("United States")
            .assert_see("India")
            .assert_see("data-livecell-confirm-leave")
            .assert_see("Reset")
            .assert_dont_see("Cancel");

        // 修改字段触发脏态，提交时按 PanelDefaults 自动 trim 并附带乐观锁版本。
        page.set("field:title", "  New Brand  ")
            .sync()
            .await
            .unwrap();
        page.assert_see("data-kxed-unsaved");

        // 服务端同时改写了返回值时，form_key 递增防止浏览器保留旧输入值。
        *store.server_suffix.lock().unwrap() = Some("!".to_owned());
        let saved = page.call(ACTION_FORM_SAVE, []).await.unwrap();
        assert!(saved.error.is_none());
        assert_eq!(store.current()["title"], json!("New Brand!"));
        assert_eq!(store.current()["version"], json!(2));
        page.assert_see("data-livecell-key=\"fly-form-1\"")
            .assert_dont_see("data-kxed-unsaved");

        // 字段级与表单级错误标准化回显。
        *store.next_error.lock().unwrap() =
            Some(ResourceError::validation("title", "Duplicate name"));
        let field_err = page
            .set("field:title", "Dup")
            .call(ACTION_FORM_SAVE, [])
            .await
            .unwrap();
        assert!(field_err.effects.iter().any(|e| matches!(
            e,
            Effect::Validation { errors } if errors.to_string().contains("Duplicate name")
        )));

        *store.next_error.lock().unwrap() = Some(ResourceError::conflict("Locked by admin"));
        page.call(ACTION_FORM_SAVE, []).await.unwrap();
        page.assert_see("Locked by admin");
    })
    .await;
}

#[tokio::test]
async fn fly_form_enters_refresh_pending_on_reload_failure_and_recovers_without_resaving() {
    let store = SettingsStore::new("Initial", 1);
    let runtime = LivecellRuntime::default();
    let s = store.clone();
    runtime
        .page("/settings", move || SettingsPage {
            store: s.clone(),
            form: FlyForm::new().version_field("version"),
            read_only: false,
        })
        .unwrap();

    let mut page = runtime
        .test("/settings", Viewer::anonymous())
        .await
        .unwrap();
    *store.fail_reload.lock().unwrap() = true;
    page.set("field:title", "Saved Once")
        .call(ACTION_FORM_SAVE, [])
        .await
        .unwrap();
    assert_eq!(store.save_count(), 1);
    page.assert_see(ACTION_FORM_RELOAD)
        .assert_dont_see("data-kxed-unsaved")
        .assert_dont_see("data-livecell-validate=\"true\"");

    // 处于刷新保护态时直接再次提交会被拦截，不二次写库。
    let _ = page.call(ACTION_FORM_SAVE, []).await.unwrap();
    assert_eq!(store.save_count(), 1);

    // 恢复读库后点击只读刷新退出保护态并回到最新记录。
    *store.fail_reload.lock().unwrap() = false;
    page.call(ACTION_FORM_RELOAD, []).await.unwrap();
    assert_eq!(store.save_count(), 1);
    page.assert_see("Saved Once").assert_see(ACTION_FORM_SAVE);
}

#[tokio::test]
async fn fly_form_remount_detects_version_conflict_and_blocks_overwrite() {
    let store = SettingsStore::new("V1", 1);
    let runtime = LivecellRuntime::default();
    runtime.set_recovery_keys(vec![[9; 32]]).unwrap();
    runtime.set_recovery_enabled(true);
    let s = store.clone();
    runtime
        .page("/settings", move || SettingsPage {
            store: s.clone(),
            form: FlyForm::new().version_field("version"),
            read_only: false,
        })
        .unwrap();

    let mut page = runtime
        .test("/settings", Viewer::anonymous())
        .await
        .unwrap();
    page.set("field:title", "My Draft");
    // 另一进程并发修改了版本，客户端断线重挂回放草稿时应检出冲突并禁止保存覆盖。
    *store.state.lock().unwrap() =
        json!({ "title": "V2 From Other", "region": "us", "version": 2 });
    let mut remounted = page.remount_on(&runtime, "/settings").await.unwrap();
    remounted
        .assert_see("data-kxed-unsaved")
        .assert_see("My Draft")
        .assert_see("changed or deleted by someone else");
    let _ = remounted.call(ACTION_FORM_SAVE, []).await.unwrap();
    assert_eq!(store.save_count(), 0);
    assert_eq!(store.current()["title"], json!("V2 From Other"));
}

struct DualFormPage {
    left: FlyForm,
    right: FlyForm,
    saved_left: Arc<Mutex<Option<Value>>>,
}

impl DualFormPage {
    fn left_schema() -> Schema {
        Schema::new()
            .component(TextInput::make("query").required())
            .component(
                Select::make("kind")
                    .options_async(|_| async { Ok(vec![SelectOption::new("fast", "Fast")]) }),
            )
    }

    fn right_schema() -> Schema {
        Schema::new().component(TextInput::make("note").required())
    }
}

impl LiveComponent for DualFormPage {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        self.left
            .load(
                ctx,
                &Self::left_schema(),
                json!({ "query": "a", "kind": "fast" }),
            )
            .await
            .map_err(crate::LiveError::from)?;
        self.right
            .load(ctx, &Self::right_schema(), json!({ "note": "keep" }))
            .await
            .map_err(crate::LiveError::from)?;
        Ok(())
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        if self.left.handle_event(&event, ctx).is_some()
            || self.right.handle_event(&event, ctx).is_some()
        {
            return Ok(());
        }
        if self.left.is_submit_event(&event) {
            let slot = self.saved_left.clone();
            let outcome = self
                .left
                .submit_with(&Self::left_schema(), ctx, |data| async move {
                    *slot.lock().unwrap() = Some(data.clone());
                    Ok(data)
                })
                .await;
            assert_eq!(outcome, FlyFormOutcome::Saved);
        }
        Ok(())
    }

    fn render<'a>(&'a self, ctx: RenderCtx<'a>) -> impl RenderSsr + 'a {
        (
            self.left.render(
                ctx,
                Self::left_schema(),
                FlyFormRender::new().submit_label("Run"),
            ),
            self.right
                .render(ctx, Self::right_schema(), FlyFormRender::new()),
        )
    }

    fn schema_state(&self) -> Value {
        merge_schema_states([self.left.state(), self.right.state()])
    }
}

#[tokio::test]
async fn scoped_fly_forms_isolate_fields_async_options_and_preserve_sibling_drafts() {
    let saved_left = Arc::new(Mutex::new(None));
    let runtime = LivecellRuntime::default();
    let slot = saved_left.clone();
    runtime
        .page("/dual", move || DualFormPage {
            left: FlyForm::scoped("left")
                .without_confirm_leave()
                .without_success_notification(),
            right: FlyForm::scoped("right"),
            saved_left: slot.clone(),
        })
        .unwrap();

    let mut page = runtime.test("/dual", Viewer::anonymous()).await.unwrap();
    page.assert_see("name=\"left.query\"")
        .assert_see("name=\"right.note\"")
        .assert_see("Fast");

    // 两个表单各自改值，保存 left 不应丢弃 right 的未保存草稿。
    let reply = page
        .set("field:left.query", "hello")
        .set("field:right.note", "unsaved-right")
        .call("$form.left.save", [])
        .await
        .unwrap();
    assert_eq!(
        saved_left.lock().unwrap().clone(),
        Some(json!({ "query": "hello", "kind": "fast" }))
    );
    assert!(reply.effects.iter().any(|e| matches!(
        e,
        Effect::Morph { html, .. } if html.contains("unsaved-right")
    )));
}

#[test]
fn fly_form_render_supports_read_only_and_binds_upload_page_context() {
    let form = FlyForm::new()
        .upload_page("brand-settings", Some("global".to_owned()))
        .without_confirm_leave();
    let ctx = RenderCtx::new("test", 0);
    let (html, collections) = crate::store::rendered::collect(|| {
        form.render(
            ctx,
            Schema::new().component(TextInput::make("name")),
            FlyFormRender::new().without_submit(),
        )
        .render_to_string()
    });
    let upload = crate::store::rendered::upload_context_of(&collections, "/settings", "avatar");
    assert!(!html.contains("data-livecell-confirm-leave"));
    assert!(!html.contains(ACTION_FORM_SAVE));
    assert_eq!(upload.resource.as_deref(), Some("brand-settings"));
    assert_eq!(upload.record_id.as_deref(), Some("global"));
    assert_eq!(
        FlyFormSubmitRejection::Validation,
        FlyFormSubmitRejection::Validation
    );
}

#[test]
fn a_fly_form_with_one_section_keeps_its_actions_in_that_block() {
    let draw = |names: &[&'static str]| {
        let schema = names.iter().fold(Schema::new(), |schema, name| {
            let fields = Schema::new().component(TextInput::make(*name));
            schema.component(
                Section::make(*name)
                    .columns(1u8)
                    .columns_md(3u8)
                    .schema(fields),
            )
        });
        FlyForm::new()
            .render(RenderCtx::new("test", 0), schema, FlyFormRender::new())
            .render_to_string()
    };
    let one = draw(&["rules"]);
    assert!(!one.contains("data-kxed-blocks"), "{one}");
    assert!(!one.contains("kxed-resource-form-footer"), "{one}");
    let two = draw(&["rules", "limits"]);
    assert!(two.contains("data-kxed-blocks"), "{two}");
}

#[test]
fn read_only_fly_form_omits_leave_confirm_and_empty_actions_even_with_panel_hooks() {
    use crate::hooks::{
        FormHook, HookAmbient, RenderHookRegistration, RenderHookRegistry, RenderHookRuntime,
    };

    let form = FlyForm::new();
    let mut registry = RenderHookRegistry::new();
    registry.add(RenderHookRegistration::new(
        FormHook::FieldsBefore,
        |_, sink| {
            sink.render(kxed_view::view! { <span data-hook="fields-before"></span> });
        },
    ));
    let runtime = RenderHookRuntime::new(&registry, HookAmbient::new());
    let ctx = RenderCtx::new("test", 0).with_hook_runtime(runtime);
    let html = form
        .render(
            ctx,
            Schema::new().component(TextInput::make("name")),
            FlyFormRender::new().with_read_only(true),
        )
        .render_to_string();
    assert!(html.contains("data-hook=\"fields-before\""), "{html}");
    assert!(!html.contains("data-livecell-confirm-leave"), "{html}");
    assert!(!html.contains("kxed-resource-form-actions"), "{html}");

    registry.add(RenderHookRegistration::new(
        FormHook::ActionsStart,
        |_, sink| {
            sink.render(kxed_view::view! { <span data-hook="actions-start"></span> });
        },
    ));
    let runtime_with_actions = RenderHookRuntime::new(&registry, HookAmbient::new());
    let ctx_with_actions = RenderCtx::new("test", 0).with_hook_runtime(runtime_with_actions);
    let html_with_actions = form
        .render(
            ctx_with_actions,
            Schema::new().component(TextInput::make("name")),
            FlyFormRender::new().with_read_only(true),
        )
        .render_to_string();
    assert!(
        html_with_actions.contains("kxed-resource-form-actions"),
        "{html_with_actions}"
    );
    assert!(
        html_with_actions.contains("data-hook=\"actions-start\""),
        "{html_with_actions}"
    );
}
