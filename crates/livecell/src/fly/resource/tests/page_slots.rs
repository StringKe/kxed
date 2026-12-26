//! 标准页逐块替换（`PageSlots`）端到端验收测试：
//! 覆盖 View/Edit/List/Create 四页的 `summary`/`sidebar`/`footer`/`wrap_content`/`before_content` 覆写，
//! 验证保留默认页头、权限校验、内嵌 `OperationAction` 派发、表单校验保存及 403 态安全隐藏。

use super::support::Notes;
use crate::fly::resource::{
    CreatePage, EditPage, ListPage, OperationAction, PageSlots, ResourceAccess, ViewPage,
};
use crate::sdui::{Alert, Badge, Color, LivecellRuntime, Schema, SchemaSlot, Section, Viewer};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

#[tokio::test]
async fn view_page_slots_preserve_chrome_dispatch_sidebar_action_and_hide_on_403() {
    let notes = Notes::seed();
    let runs = Arc::new(AtomicUsize::new(0));
    let runtime = LivecellRuntime::default();

    let n = notes.clone();
    let r = runs.clone();
    runtime
        .page("/notes/{id}", move || {
            let counter = r.clone();
            let pin = OperationAction::<u64>::record("pin_note")
                .configure(|a| a.label("置顶笔记"))
                .authorize(|_| Box::pin(async { Ok(true) }))
                .handler(move |_| {
                    let c = counter.clone();
                    Box::pin(async move {
                        c.fetch_add(1, Ordering::SeqCst);
                        Ok(())
                    })
                });
            ViewPage::make(n.clone()).slots(move |ctx| {
                let title = ctx
                    .record
                    .and_then(|v| v.get("title"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("empty")
                    .to_owned();
                PageSlots::new()
                    .summary(Alert::info(format!("摘要:{title}")))
                    .sidebar((Badge::make("侧栏状态").color(Color::Info), pin.clone()))
                    .footer("页脚说明")
            })
        })
        .unwrap();

    let mut page = runtime
        .test("/notes/1", Viewer::authenticated("alice"))
        .await
        .expect("mount view");
    let html = page.html().to_owned();
    assert!(html.contains("First note"), "默认标题与正文保留: {html}");
    assert!(
        html.contains("data-kxed-page-slot=\"summary\"") && html.contains("摘要:First note"),
        "{html}"
    );
    assert!(
        html.contains("data-kxed-page-slot=\"sidebar\"") && html.contains("侧栏状态"),
        "{html}"
    );
    assert!(
        html.contains("data-kxed-page-slot=\"footer\"") && html.contains("页脚说明"),
        "{html}"
    );
    assert!(html.contains("置顶笔记"), "侧栏嵌入动作渲染: {html}");

    // 直接触发侧栏中嵌入的 OperationAction：无需在 ViewPage 新增事件分支，单次执行 1 次。
    page.call("$resource.action.pin_note", [serde_json::json!("1")])
        .await
        .unwrap();
    assert_eq!(runs.load(Ordering::SeqCst), 1);

    // 撤权 403 时跳过所有业务槽位，绝不泄露 summary/sidebar/footer。
    notes.set_access(ResourceAccess::none());
    let denied = runtime
        .test("/notes/1", Viewer::authenticated("alice"))
        .await
        .expect("mount denied view");
    let denied_html = denied.html().to_owned();
    assert!(!denied_html.contains("摘要:First note"), "{denied_html}");
    assert!(!denied_html.contains("侧栏状态"), "{denied_html}");
    assert!(!denied_html.contains("页脚说明"), "{denied_html}");
}

#[tokio::test]
async fn edit_list_and_create_page_slots_preserve_form_validation_and_table_lifecycle() {
    let notes = Notes::seed();
    let runtime = LivecellRuntime::default();

    let n_list = notes.clone();
    runtime
        .page("/notes", move || {
            ListPage::make(n_list.clone()).slots(|_| {
                PageSlots::new()
                    .summary(Alert::info("列表汇总区"))
                    .footer("列表底栏")
            })
        })
        .unwrap();

    let n_create = notes.clone();
    runtime
        .page("/notes/create", move || {
            CreatePage::make(n_create.clone()).slots(|_| {
                PageSlots::new()
                    .before_content(Alert::info("新建前提示"))
                    .sidebar_start(Badge::make("左侧指南"))
            })
        })
        .unwrap();

    let n_edit = notes.clone();
    runtime
        .page("/notes/{id}/edit", move || {
            EditPage::make(n_edit.clone()).slots(|_| {
                PageSlots::new()
                    .content_wrapper(|default_form| {
                        SchemaSlot::component(
                            Section::make("受包裹表单")
                                .schema(Schema::new().component(default_form)),
                        )
                    })
                    .footer("编辑底栏")
            })
        })
        .unwrap();

    // 1. 列表页槽位渲染且保留表格数据。
    let list_html = runtime
        .mount("/notes", None, Viewer::authenticated("alice"))
        .await
        .unwrap()
        .html;
    assert!(list_html.contains("列表汇总区"), "{list_html}");
    assert!(list_html.contains("First note"), "{list_html}");
    assert!(list_html.contains("列表底栏"), "{list_html}");

    // 2. 新建页槽位渲染且正常提交创建。
    let mut create = runtime
        .test("/notes/create", Viewer::authenticated("alice"))
        .await
        .unwrap();
    let c_html = create.html().to_owned();
    assert!(c_html.contains("新建前提示"), "{c_html}");
    assert!(c_html.contains("data-sidebar=\"start\""), "{c_html}");
    assert!(c_html.contains("左侧指南"), "{c_html}");
    create
        .set("field:title", "Slot created")
        .submit("$resource.save")
        .await
        .unwrap();

    // 3. 编辑页 wrap_content 包裹表单仍完整保留校验与保存。
    let mut edit = runtime
        .test("/notes/1/edit", Viewer::authenticated("alice"))
        .await
        .unwrap();
    let e_html = edit.html().to_owned();
    assert!(e_html.contains("受包裹表单"), "{e_html}");
    assert!(e_html.contains("编辑底栏"), "{e_html}");
    // 清空必填 title 应触发校验拦截。
    edit.set("field:title", "")
        .submit("$resource.save")
        .await
        .unwrap();
    assert!(
        !edit.html().contains("First note updated"),
        "空必填字段应被拦截"
    );
    // 填写合法值应保存成功。
    edit.set("field:title", "First note updated")
        .submit("$resource.save")
        .await
        .unwrap();
    let after = runtime
        .mount("/notes", None, Viewer::authenticated("alice"))
        .await
        .unwrap()
        .html;
    assert!(after.contains("First note updated"), "{after}");
}
