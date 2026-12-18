use crate::fly::panel::defaults::scope_async;
use crate::fly::panel::PanelDefaults;
use crate::fly::parts::{PageActionOutcome, PageActions};
use crate::fly::{ResourceAction, ResourceError};
use crate::sdui::fields::TextInput;
use crate::sdui::{
    modal_field, Color, ComponentEvent, Effect, EventCtx, LiveComponent, LiveResult,
    LivecellRuntime, Modal, MountCtx, RenderCtx, RenderSsr, RenderSsrExt, ResourcePage, Schema,
    Viewer,
};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

struct ActionsHostPage {
    actions: PageActions,
    allowed: Arc<Mutex<BTreeSet<String>>>,
    executed: Arc<Mutex<Vec<(String, Value)>>>,
    next_error: Arc<Mutex<Option<ResourceError>>>,
    use_split_step: bool,
}

impl LiveComponent for ActionsHostPage {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        let allowed = self.allowed.clone();
        self.actions
            .refresh(ctx.viewer(), None, move |name| {
                let allowed = allowed.clone();
                let name = name.to_owned();
                async move { Ok(allowed.lock().unwrap().contains(&name)) }
            })
            .await
            .map_err(crate::LiveError::from)
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        if self.actions.apply(&event, ctx.fields()) {
            return Ok(());
        }
        if self.use_split_step {
            if let Some(pending) = self.actions.match_call(&event) {
                let is_allowed = self.allowed.lock().unwrap().contains(pending.name());
                if let Ok(validated) = self.actions.validate_call(pending, is_allowed, ctx) {
                    let result = match self.next_error.lock().unwrap().take() {
                        Some(err) => Err(err),
                        None => {
                            self.executed
                                .lock()
                                .unwrap()
                                .push((validated.name().to_owned(), validated.data().clone()));
                            Ok(())
                        }
                    };
                    self.actions.finish_call(validated, result, ctx);
                }
            }
            return Ok(());
        }
        let allowed = self.allowed.clone();
        let executed = self.executed.clone();
        let next_error = self.next_error.clone();
        let _ = self
            .actions
            .dispatch(
                &event,
                ctx,
                move |name| {
                    let allowed = allowed.clone();
                    let name = name.to_owned();
                    async move { Ok(allowed.lock().unwrap().contains(&name)) }
                },
                move |name, data| {
                    let executed = executed.clone();
                    let next_error = next_error.clone();
                    let name = name.to_owned();
                    let data = data.clone();
                    async move {
                        if let Some(err) = next_error.lock().unwrap().take() {
                            return Err(err);
                        }
                        executed.lock().unwrap().push((name, data));
                        Ok(())
                    }
                },
            )
            .await;
        Ok(())
    }

    fn render<'a>(&'a self, ctx: RenderCtx<'a>) -> impl RenderSsr + 'a {
        self.actions
            .apply_to_page(ResourcePage::make("Demo"))
            .render(ctx, "")
    }
}

fn sample_actions() -> Vec<ResourceAction> {
    vec![
        ResourceAction::page("refresh")
            .configure(|a| a.label("立即刷新"))
            .popconfirm("确认立即刷新？")
            .success_notification("已刷新缓存"),
        ResourceAction::page("announce")
            .configure(|a| {
                a.label("发布公告").modal(
                    Modal::make("发布公告")
                        .schema(Schema::new().component(TextInput::make("title").required()))
                        .submit_label("发布"),
                )
            })
            .success_notification("公告已发布"),
        ResourceAction::page("sync").configure(|a| a.label("同步配置")),
        ResourceAction::page("purge")
            .configure(|a| a.label("清空缓存").color(Color::Danger))
            .popconfirm("确认清空？"),
    ]
}

#[test]
fn page_actions_enforces_header_limit_overflow_more_menu_and_danger_divider() {
    let mut actions = PageActions::new(sample_actions());
    // 默认 fail-closed：未 refresh 前不渲染任何动作。
    assert!(actions.controls("hdr").is_empty());
    assert!(!actions.has_allowed());

    actions.allow_all(&Viewer::anonymous());
    assert!(actions.has_allowed());
    let html = actions
        .apply_to_page(ResourcePage::make("Demo"))
        .render(RenderCtx::new("test", 0), "")
        .render_to_string();
    // 上限 3：前 2 个普通动作平铺，第 3 个与危险动作收进「更多」菜单且危险动作在分隔线后。
    assert!(html.contains("立即刷新"), "{html}");
    assert!(html.contains("发布公告"), "{html}");
    assert!(html.contains("kxed-menu-divider"), "{html}");
    assert!(html.contains("清空缓存"), "{html}");
    let divider_pos = html.find("kxed-menu-divider").unwrap();
    let danger_pos = html.find("清空缓存").unwrap();
    assert!(danger_pos > divider_pos);
}

#[tokio::test]
async fn page_actions_handles_auth_popconfirm_modal_validation_and_field_errors() {
    let allowed = Arc::new(Mutex::new(BTreeSet::from([
        "refresh".to_owned(),
        "announce".to_owned(),
    ])));
    let executed = Arc::new(Mutex::new(Vec::new()));
    let next_error = Arc::new(Mutex::new(None));
    let runtime = LivecellRuntime::default();
    let (a, e, err) = (allowed.clone(), executed.clone(), next_error.clone());
    runtime
        .page("/demo", move || ActionsHostPage {
            actions: PageActions::new(sample_actions()).with_namespace("demo"),
            allowed: a.clone(),
            executed: e.clone(),
            next_error: err.clone(),
            use_split_step: false,
        })
        .unwrap();

    let defaults = PanelDefaults::new().trim_text_inputs();
    scope_async(defaults, async {
        let mut page = runtime.test("/demo", Viewer::anonymous()).await.unwrap();
        page.assert_see("立即刷新")
            .assert_see("发布公告")
            .assert_dont_see("同步配置")
            .assert_dont_see("清空缓存");

        // 未授权动作直接调用被拒绝。
        let denied = page.call("fly_action:demo:sync", []).await.unwrap();
        assert!(denied.error.is_none());
        assert!(executed.lock().unwrap().is_empty());

        // Modal 必填字段校验拦截空提交。
        let invalid = page.call("fly_action:demo:announce", []).await.unwrap();
        let title_path = modal_field("fly-action:demo:announce", "title");
        assert!(invalid.effects.iter().any(|ef| matches!(
            ef,
            Effect::Validation { errors } if errors.get(&title_path).is_some()
        )));

        // Modal 字段错落回 Modal 且不重复弹 toast。
        *next_error.lock().unwrap() = Some(ResourceError::validation("title", "标题重复"));
        let err_reply = page
            .set(format!("field:{title_path}"), "  Hello  ")
            .call("fly_action:demo:announce", [])
            .await
            .unwrap();
        assert!(err_reply.effects.iter().any(|ef| matches!(
            ef,
            Effect::Validation { errors } if errors.to_string().contains("标题重复")
        )));
        assert!(!err_reply.effects.iter().any(|ef| matches!(
            ef,
            Effect::Morph { target, html } if target == "livecell-notifications" && html.contains("标题重复")
        )));

        // 成功执行：字段经过 trim 并弹成功通知。
        let ok_reply = page.call("fly_action:demo:announce", []).await.unwrap();
        assert!(ok_reply.effects.iter().any(|ef| matches!(
            ef,
            Effect::Morph { target, html } if target == "livecell-notifications" && html.contains("公告已发布")
        )));
        assert_eq!(
            executed.lock().unwrap().as_slice(),
            &[("announce".to_owned(), json!({ "title": "Hello" }))]
        );
    })
    .await;
}

#[tokio::test]
async fn page_actions_split_step_api_and_bound_procedures_work() {
    let mut defs = sample_actions();
    defs.push(ResourceAction::page("rebuild").run("demo.rebuild"));
    let actions = PageActions::new(defs);
    assert_eq!(actions.bound_procedures(), vec!["demo.rebuild"]);
    assert_eq!(
        PageActionOutcome::Succeeded {
            action: "refresh".to_owned()
        },
        PageActionOutcome::Succeeded {
            action: "refresh".to_owned()
        }
    );

    let allowed = Arc::new(Mutex::new(BTreeSet::from(["refresh".to_owned()])));
    let executed = Arc::new(Mutex::new(Vec::new()));
    let next_error = Arc::new(Mutex::new(None));
    let runtime = LivecellRuntime::default();
    let (a, e, err) = (allowed.clone(), executed.clone(), next_error.clone());
    runtime
        .page("/split", move || ActionsHostPage {
            actions: PageActions::new(sample_actions()),
            allowed: a.clone(),
            executed: e.clone(),
            next_error: err.clone(),
            use_split_step: true,
        })
        .unwrap();

    let mut page = runtime.test("/split", Viewer::anonymous()).await.unwrap();
    let reply = page.call("$resource.action.refresh", []).await.unwrap();
    assert!(reply.effects.iter().any(|ef| matches!(
        ef,
        Effect::Morph { target, html } if target == "livecell-notifications" && html.contains("已刷新缓存")
    )));
    assert_eq!(executed.lock().unwrap().len(), 1);
}
