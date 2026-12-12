use super::support::Notes;
use crate::fly::resource::{
    CreatePage, EditPage, EmbeddedRelation, ListPage, ResourceAccess, ViewPage,
};
use crate::hooks::{
    HookAmbient, HookResourcePageKind, HookScope, PageHook, RenderHookRegistration,
    RenderHookRegistry, RenderHookRuntime, ResourceHook,
};
use crate::sdui::{
    ComponentEvent, EventCtx, LiveComponent, LiveResult, LivecellRuntime, MountCtx, RenderCtx,
    RenderSink, Stat, Viewer,
};
use std::sync::Arc;

struct WithHooks<C> {
    inner: C,
    registry: Arc<RenderHookRegistry>,
}

impl<C: LiveComponent> LiveComponent for WithHooks<C> {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        self.inner.mount(ctx).await
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        self.inner.event(event, ctx).await
    }

    fn render(&self, ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        let runtime = RenderHookRuntime::new(&self.registry, HookAmbient::new());
        let ctx = ctx.with_hook_runtime(runtime);
        self.inner.render(ctx, sink);
    }

    fn schema_state(&self) -> serde_json::Value {
        self.inner.schema_state()
    }
}

#[tokio::test]
async fn list_page_fires_three_resource_hooks_and_skips_them_on_error() {
    let mut reg = RenderHookRegistry::new();
    let list_scope = HookScope::all([
        HookScope::resource("notes"),
        HookScope::ResourcePage(HookResourcePageKind::List),
    ]);
    reg.add(
        RenderHookRegistration::new(ResourceHook::ListBefore, |_, sink| {
            sink.buf.push_escaped("[list-before]");
        })
        .scope(list_scope.clone()),
    );
    reg.add(
        RenderHookRegistration::new(ResourceHook::ListHeaderWidgetsAfter, |_, sink| {
            sink.buf.push_escaped("[after-widgets]");
        })
        .scope(list_scope.clone()),
    );
    reg.add(
        RenderHookRegistration::new(ResourceHook::ListAfter, |_, sink| {
            sink.buf.push_escaped("[list-after]");
        })
        .scope(list_scope),
    );
    reg.add(
        RenderHookRegistration::new(PageHook::ErrorPageBefore, |_, sink| {
            sink.buf.push_escaped("[err-before]");
        })
        .scope(HookScope::StatusError),
    );
    reg.add(
        RenderHookRegistration::new(PageHook::ErrorPageAfter, |_, sink| {
            sink.buf.push_escaped("[err-after]");
        })
        .scope(HookScope::StatusCode(403)),
    );
    let registry = Arc::new(reg);

    // 正常列表页：触发 ListBefore -> header_widgets -> ListHeaderWidgetsAfter -> table -> ListAfter
    let notes = Notes::seed();
    let runtime = LivecellRuntime::default();
    let n1 = notes.clone();
    let r1 = registry.clone();
    runtime
        .page("/notes", move || WithHooks {
            inner: ListPage::make(n1.clone())
                .header_summary(|_, _, _| async { Ok(vec![Stat::make("Total", "2")]) }),
            registry: r1.clone(),
        })
        .unwrap();

    let html = runtime
        .mount("/notes", None, Viewer::anonymous())
        .await
        .unwrap()
        .html;
    let before = html.find("[list-before]").expect("ListBefore");
    let widgets = html
        .find("kxed-list-header-widgets")
        .expect("header widgets");
    let after_w = html
        .find("[after-widgets]")
        .expect("ListHeaderWidgetsAfter");
    let table = html.find("First note").expect("table row");
    let after = html.find("[list-after]").expect("ListAfter");
    assert!(before < widgets && widgets < after_w && after_w < table && table < after);
    assert!(!html.contains("[err-before]"), "{html}");

    // 403 错误列表页：跳过全部 ResourceHook，触发 ErrorPageBefore/After 且 StatusError/StatusCode(403) 命中
    notes.set_access(ResourceAccess::none());
    let err_html = runtime
        .mount("/notes", None, Viewer::anonymous())
        .await
        .unwrap()
        .html;
    assert!(!err_html.contains("[list-before]"), "{err_html}");
    assert!(!err_html.contains("[after-widgets]"), "{err_html}");
    assert!(!err_html.contains("[list-after]"), "{err_html}");
    assert!(err_html.contains("[err-before]"), "{err_html}");
    assert!(err_html.contains("[err-after]"), "{err_html}");
}

#[tokio::test]
async fn create_and_edit_pages_fire_hooks_and_edit_carries_record_payload() {
    let mut reg = RenderHookRegistry::new();
    reg.add(
        RenderHookRegistration::new(ResourceHook::CreateFormBefore, |_, sink| {
            sink.buf.push_escaped("[create-before]");
        })
        .scope(HookScope::ResourcePage(HookResourcePageKind::Create)),
    );
    reg.add(
        RenderHookRegistration::new(ResourceHook::CreateFormAfter, |_, sink| {
            sink.buf.push_escaped("[create-after]");
        })
        .scope(HookScope::ResourcePage(HookResourcePageKind::Create)),
    );
    reg.add(
        RenderHookRegistration::new(ResourceHook::EditFormBefore, |ctx, sink| {
            let title = ctx
                .record()
                .and_then(|v| v.get("title"))
                .and_then(|v| v.as_str())
                .unwrap_or("missing");
            sink.buf.push_escaped(&format!("[edit-before:{title}]"));
        })
        .scope(HookScope::ResourcePage(HookResourcePageKind::Edit)),
    );
    reg.add(
        RenderHookRegistration::new(ResourceHook::EditFormAfter, |ctx, sink| {
            let id = ctx
                .record()
                .and_then(|v| v.get("id"))
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            sink.buf.push_escaped(&format!("[edit-after:{id}]"));
        })
        .scope(HookScope::ResourcePage(HookResourcePageKind::Edit)),
    );
    let registry = Arc::new(reg);

    let notes = Notes::seed();
    let runtime = LivecellRuntime::default();
    let (n1, r1) = (notes.clone(), registry.clone());
    runtime
        .page("/notes/create", move || WithHooks {
            inner: CreatePage::make(n1.clone()),
            registry: r1.clone(),
        })
        .unwrap();
    let (n2, r2) = (notes.clone(), registry.clone());
    runtime
        .page("/notes/{id}/edit", move || WithHooks {
            inner: EditPage::make(n2.clone()),
            registry: r2.clone(),
        })
        .unwrap();

    let create_html = runtime
        .mount("/notes/create", None, Viewer::anonymous())
        .await
        .unwrap()
        .html;
    assert!(create_html.contains("[create-before]"), "{create_html}");
    assert!(create_html.contains("[create-after]"), "{create_html}");

    let edit_html = runtime
        .mount("/notes/1/edit", None, Viewer::anonymous())
        .await
        .unwrap()
        .html;
    assert!(
        edit_html.contains("[edit-before:First note]"),
        "EditFormBefore must carry current record: {edit_html}"
    );
    assert!(
        edit_html.contains("[edit-after:1]"),
        "EditFormAfter must carry current record: {edit_html}"
    );
}

#[tokio::test]
async fn view_page_and_embedded_relations_fire_all_hooks_with_isolated_child_parent_id() {
    let mut reg = RenderHookRegistry::new();
    reg.add(
        RenderHookRegistration::new(ResourceHook::ViewBefore, |ctx, sink| {
            let title = ctx
                .record()
                .and_then(|v| v.get("title"))
                .and_then(|v| v.as_str())
                .unwrap_or("none");
            sink.buf.push_escaped(&format!("[view-before:{title}]"));
        })
        .scope(HookScope::ResourcePage(HookResourcePageKind::View)),
    );
    reg.add(
        RenderHookRegistration::new(ResourceHook::ViewDetailAfter, |_, sink| {
            sink.buf.push_escaped("[view-detail-after]");
        })
        .scope(HookScope::ResourcePage(HookResourcePageKind::View)),
    );
    reg.add(
        RenderHookRegistration::new(ResourceHook::ViewAfter, |_, sink| {
            sink.buf.push_escaped("[view-after]");
        })
        .scope(HookScope::ResourcePage(HookResourcePageKind::View)),
    );
    reg.add(
        RenderHookRegistration::new(ResourceHook::RelationsBefore, |_, sink| {
            sink.buf.push_escaped("[rel-before]");
        })
        .scope(HookScope::ResourcePage(HookResourcePageKind::View)),
    );
    reg.add(
        RenderHookRegistration::new(ResourceHook::RelationsTabsStart, |_, sink| {
            sink.buf.push_escaped("[rel-tabs-start]");
        })
        .scope(HookScope::ResourcePage(HookResourcePageKind::View)),
    );
    reg.add(
        RenderHookRegistration::new(ResourceHook::RelationsTabsEnd, |_, sink| {
            sink.buf.push_escaped("[rel-tabs-end]");
        })
        .scope(HookScope::ResourcePage(HookResourcePageKind::View)),
    );
    reg.add(
        RenderHookRegistration::new(ResourceHook::RelationsAfter, |_, sink| {
            sink.buf.push_escaped("[rel-after]");
        })
        .scope(HookScope::ResourcePage(HookResourcePageKind::View)),
    );
    // 嵌套子 ListPage 应覆盖为 HookResourcePageKind::List 并携带 parent_id = Some("1")
    reg.add(
        RenderHookRegistration::new(ResourceHook::ListBefore, |ctx, sink| {
            let parent = ctx.ambient().parent_id.unwrap_or("none");
            sink.buf
                .push_escaped(&format!("[child-list-parent:{parent}]"));
        })
        .scope(HookScope::ResourcePage(HookResourcePageKind::List)),
    );
    let registry = Arc::new(reg);

    let notes = Notes::seed();
    let runtime = LivecellRuntime::default();
    let n1 = notes.clone();
    let r1 = registry.clone();
    runtime
        .page("/notes/{id}", move || {
            let child = n1.clone();
            WithHooks {
                inner: ViewPage::make(n1.clone()).relation(EmbeddedRelation::new(
                    "related",
                    "Related",
                    move |_| child.clone(),
                )),
                registry: r1.clone(),
            }
        })
        .unwrap();

    let html = runtime
        .mount("/notes/1", None, Viewer::anonymous())
        .await
        .unwrap()
        .html;

    let v_before = html.find("[view-before:First note]").expect("ViewBefore");
    let v_detail_after = html.find("[view-detail-after]").expect("ViewDetailAfter");
    let rel_before = html.find("[rel-before]").expect("RelationsBefore");
    let tabs_start = html.find("[rel-tabs-start]").expect("RelationsTabsStart");
    let tabs_end = html.find("[rel-tabs-end]").expect("RelationsTabsEnd");
    let child_parent = html
        .find("[child-list-parent:1]")
        .expect("child ListPage must receive parent_id=1");
    let rel_after = html.find("[rel-after]").expect("RelationsAfter");
    let v_after = html.find("[view-after]").expect("ViewAfter");

    assert!(v_before < v_detail_after && v_detail_after < rel_before);
    assert!(rel_before < tabs_start && tabs_start < tabs_end);
    assert!(tabs_end < child_parent && child_parent < rel_after && rel_after < v_after);
}
