//! `PageWorkbench` 托管表单字段联动（`after_state_updated` / 异步回调 / 远程选择）验收测试。

use crate::fly::{
    CreatePage, FlyForm, FlyFormRender, FlyPage, PageBody, PageContract, PageScope, PageWorkbench,
    RefreshPlan, RefreshTarget, ResourceAccess, ResourceContract, ResourceError, ResourceRoutes,
};
use crate::sdui::fields::{RemoteOptionsPage, Select, SelectOption};
use crate::sdui::schema::FieldMutations;
use crate::sdui::{LivecellRuntime, PageLanguage, Schema, TextInput, Viewer};
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

struct DemoResource {
    hooks: Arc<AtomicUsize>,
}

impl ResourceContract for DemoResource {
    type Record = Value;
    type Id = u64;

    fn routes() -> ResourceRoutes {
        ResourceRoutes::new("/demo-items")
    }

    fn label() -> String {
        "演示项".to_owned()
    }

    fn form() -> Schema {
        Schema::new()
    }

    fn form_for(&self, _scope: crate::fly::FormScope) -> Schema {
        let hooks = self.hooks.clone();
        Schema::new()
            .component(
                TextInput::make("note")
                    .live()
                    .after_state_updated(move |ctx| {
                        hooks.fetch_add(1, Ordering::SeqCst);
                        let val = ctx.value().as_str().unwrap_or_default();
                        ctx.set("preview", format!("sync:{val}"));
                    }),
            )
            .component(TextInput::make("preview"))
    }

    async fn access(&self, _: &Viewer, _: Option<&u64>) -> Result<ResourceAccess, ResourceError> {
        Ok(ResourceAccess::all())
    }
}

struct DualHookPage {
    left_hooks: Arc<AtomicUsize>,
    right_hooks: Arc<AtomicUsize>,
    left_watchers: Arc<AtomicUsize>,
    right_watchers: Arc<AtomicUsize>,
    sync_refreshes: Arc<AtomicUsize>,
}

impl PageContract for DualHookPage {
    fn route() -> &'static str {
        "/dual-hook"
    }

    fn localized_label(_: &impl PageLanguage) -> String {
        "双表单联动".to_owned()
    }

    async fn sync_state(
        &mut self,
        _scope: &PageScope,
        _viewer: &Viewer,
    ) -> Result<(), ResourceError> {
        self.sync_refreshes.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    fn configure(&self, workbench: &mut PageWorkbench<Self>) {
        let left_hooks = self.left_hooks.clone();
        let left_watchers = self.left_watchers.clone();
        workbench.form(
            "left",
            FlyForm::scoped("left").on_change("note", move |_, _| {
                left_watchers.fetch_add(1, Ordering::SeqCst);
            }),
            move |_, _| {
                let left_hooks = left_hooks.clone();
                Schema::new()
                    .component(
                        TextInput::make("note")
                            .live()
                            .after_state_updated(move |ctx| {
                                left_hooks.fetch_add(1, Ordering::SeqCst);
                                let val = ctx.value().as_str().unwrap_or_default();
                                ctx.set("preview", format!("left:{val}"));
                            }),
                    )
                    .component(TextInput::make("preview"))
            },
            |_, _| json!({ "note": "base", "preview": "" }),
            |_, _, data| async move { Ok(data) },
        );
        let right_hooks = self.right_hooks.clone();
        let right_watchers = self.right_watchers.clone();
        workbench.form(
            "right",
            FlyForm::scoped("right").on_change("note", move |_, _| {
                right_watchers.fetch_add(1, Ordering::SeqCst);
            }),
            move |_, _| {
                let right_hooks = right_hooks.clone();
                Schema::new()
                    .component(
                        TextInput::make("note")
                            .live()
                            .after_state_updated(move |ctx| {
                                right_hooks.fetch_add(1, Ordering::SeqCst);
                                let val = ctx.value().as_str().unwrap_or_default();
                                ctx.set("preview", format!("right:{val}"));
                            }),
                    )
                    .component(TextInput::make("preview"))
            },
            |_, _| json!({ "note": "base", "preview": "" }),
            |_, _, data| async move { Ok(data) },
        );
        workbench.refresh(RefreshPlan::new().on_field_change(
            "right",
            "note",
            [RefreshTarget::State],
        ));
    }

    fn render(&self, body: &mut PageBody<'_>) {
        body.form_part("left", FlyFormRender::new());
        body.form_part("right", FlyFormRender::new());
    }
}

#[tokio::test]
async fn workbench_and_resource_page_each_trigger_after_state_updated_once() {
    let resource_hooks = Arc::new(AtomicUsize::new(0));
    let left_hooks = Arc::new(AtomicUsize::new(0));
    let right_hooks = Arc::new(AtomicUsize::new(0));
    let left_watchers = Arc::new(AtomicUsize::new(0));
    let right_watchers = Arc::new(AtomicUsize::new(0));
    let sync_refreshes = Arc::new(AtomicUsize::new(0));

    let runtime = LivecellRuntime::default();
    let rh = resource_hooks.clone();
    runtime
        .page("/demo-items/create", move || {
            CreatePage::make(DemoResource { hooks: rh.clone() })
        })
        .unwrap();

    let (lh, rgh, lw, rw, sr) = (
        left_hooks.clone(),
        right_hooks.clone(),
        left_watchers.clone(),
        right_watchers.clone(),
        sync_refreshes.clone(),
    );
    runtime
        .page("/dual-hook", move || {
            FlyPage::new(DualHookPage {
                left_hooks: lh.clone(),
                right_hooks: rgh.clone(),
                left_watchers: lw.clone(),
                right_watchers: rw.clone(),
                sync_refreshes: sr.clone(),
            })
        })
        .unwrap();

    // 标准资源页触发 1 次，且写回派生字段。
    let mut create_page = runtime
        .test("/demo-items/create", Viewer::anonymous())
        .await
        .unwrap();
    create_page
        .set("field:note", "changed")
        .sync()
        .await
        .unwrap();
    assert_eq!(resource_hooks.load(Ordering::SeqCst), 1);
    create_page.assert_see("sync:changed");

    // 托管工作台页修改 right.note 同样恰好触发 1 次，且不串扰 left，watcher 与 RefreshPlan 均不重复调用。
    let mut wb_page = runtime
        .test("/dual-hook", Viewer::anonymous())
        .await
        .unwrap();
    let baseline_refreshes = sync_refreshes.load(Ordering::SeqCst);
    wb_page
        .set("field:right.note", "changed")
        .sync()
        .await
        .unwrap();
    assert_eq!(right_hooks.load(Ordering::SeqCst), 1);
    assert_eq!(right_watchers.load(Ordering::SeqCst), 1);
    assert_eq!(left_hooks.load(Ordering::SeqCst), 0);
    assert_eq!(left_watchers.load(Ordering::SeqCst), 0);
    assert_eq!(
        sync_refreshes.load(Ordering::SeqCst),
        baseline_refreshes + 1
    );
    wb_page.assert_see("right:changed");

    // 重复发送相同值不构成字段变更，不重复触发。
    wb_page
        .set("field:right.note", "changed")
        .sync()
        .await
        .unwrap();
    assert_eq!(right_hooks.load(Ordering::SeqCst), 1);
    assert_eq!(right_watchers.load(Ordering::SeqCst), 1);

    // 修改 left.note 只触发 left，不串扰 right。
    wb_page
        .set("field:left.note", "alpha")
        .sync()
        .await
        .unwrap();
    assert_eq!(left_hooks.load(Ordering::SeqCst), 1);
    assert_eq!(left_watchers.load(Ordering::SeqCst), 1);
    assert_eq!(right_hooks.load(Ordering::SeqCst), 1);
    assert_eq!(right_watchers.load(Ordering::SeqCst), 1);
    wb_page.assert_see("left:alpha");
}

struct AsyncAndRemotePage {
    async_hits: Arc<AtomicUsize>,
    left_remote_hits: Arc<AtomicUsize>,
    right_remote_hits: Arc<AtomicUsize>,
}

impl PageContract for AsyncAndRemotePage {
    fn route() -> &'static str {
        "/async-remote"
    }

    fn localized_label(_: &impl PageLanguage) -> String {
        "异步与远程选择".to_owned()
    }

    fn configure(&self, workbench: &mut PageWorkbench<Self>) {
        let left_remote_hits = self.left_remote_hits.clone();
        workbench.form(
            "left",
            FlyForm::scoped("left"),
            move |_, _| {
                let hits = left_remote_hits.clone();
                Schema::new().component(Select::make("assignee").remote_options(move |q| {
                    let hits = hits.clone();
                    async move {
                        hits.fetch_add(1, Ordering::SeqCst);
                        Ok::<_, String>(RemoteOptionsPage::new(
                            [SelectOption::new("l1", format!("Left:{}", q.search))],
                            false,
                        ))
                    }
                }))
            },
            |_, _| json!({ "assignee": "" }),
            |_, _, data| async move { Ok(data) },
        );

        let async_hits = self.async_hits.clone();
        let right_remote_hits = self.right_remote_hits.clone();
        workbench.form(
            "right",
            FlyForm::scoped("right"),
            move |_, _| {
                let async_hits = async_hits.clone();
                let hits = right_remote_hits.clone();
                Schema::new()
                    .component(TextInput::make("code").live().after_state_updated_async(
                        move |input| {
                            let async_hits = async_hits.clone();
                            async move {
                                async_hits.fetch_add(1, Ordering::SeqCst);
                                let val = input.value().as_str().unwrap_or_default();
                                Ok::<_, String>(
                                    FieldMutations::new().set("spec", format!("SPEC-{val}")),
                                )
                            }
                        },
                    ))
                    .component(TextInput::make("spec"))
                    .component(Select::make("assignee").remote_options(move |q| {
                        let hits = hits.clone();
                        async move {
                            hits.fetch_add(1, Ordering::SeqCst);
                            Ok::<_, String>(RemoteOptionsPage::new(
                                [SelectOption::new("r1", format!("Right:{}", q.search))],
                                false,
                            ))
                        }
                    }))
            },
            |_, _| json!({ "code": "", "spec": "", "assignee": "" }),
            |_, _, data| async move { Ok(data) },
        );
    }

    fn render(&self, body: &mut PageBody<'_>) {
        body.form_part("left", FlyFormRender::new());
        body.form_part("right", FlyFormRender::new());
    }
}

#[tokio::test]
async fn workbench_runs_async_hook_and_scoped_remote_options_without_cross_scope_leak() {
    let async_hits = Arc::new(AtomicUsize::new(0));
    let left_remote_hits = Arc::new(AtomicUsize::new(0));
    let right_remote_hits = Arc::new(AtomicUsize::new(0));

    let runtime = LivecellRuntime::default();
    let (ah, lrh, rrh) = (
        async_hits.clone(),
        left_remote_hits.clone(),
        right_remote_hits.clone(),
    );
    runtime
        .page("/async-remote", move || {
            FlyPage::new(AsyncAndRemotePage {
                async_hits: ah.clone(),
                left_remote_hits: lrh.clone(),
                right_remote_hits: rrh.clone(),
            })
        })
        .unwrap();

    let mut page = runtime
        .test("/async-remote", Viewer::anonymous())
        .await
        .unwrap();

    // 异步联动触发 1 次并写回派生字段。
    page.set("field:right.code", "SKU99").sync().await.unwrap();
    assert_eq!(async_hits.load(Ordering::SeqCst), 1);
    page.assert_see("SPEC-SKU99");

    // 打开页面时各取一次第一页；之后的搜索仅命中对应 scope，不串扰兄弟表单。
    assert_eq!(right_remote_hits.load(Ordering::SeqCst), 1);
    page.set("field:right.assignee:search", "alice")
        .sync()
        .await
        .unwrap();
    assert_eq!(right_remote_hits.load(Ordering::SeqCst), 2);
    assert_eq!(left_remote_hits.load(Ordering::SeqCst), 1);
    page.assert_see("Right:alice");
}
