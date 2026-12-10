//! Panel 的目录：与 `LivecellPlugin::with_messages` 同一种装法，装下内置与应用 FTL 的全部语言，页面按 mount 协商出的 locale 渲染。

use super::{counters, Access};
use crate::fly::panel::{LocaleSwitcher, Panel};
use crate::fly::resource::tests::support::Notes;
use crate::fly::{ResourceAccess, ACTION_DELETE, ACTION_SAVE};
use crate::sdui::i18n::Builtin;
use crate::sdui::{Catalog, I18nError, LiveErrorKind, LivecellRuntime, Locale, MountError, Viewer};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

fn panel() -> Panel {
    Panel::new("admin", "/admin", Arc::new(Access(AtomicBool::new(true))))
}

fn zh() -> Locale {
    Locale::parse("zh-CN").unwrap()
}

fn hi() -> Locale {
    Locale::parse("hi").unwrap()
}

/// `with_messages` 的装法：SDUI 与 Fly 内置目录加应用 `Builtin` 的源表，同名 key 由应用条目替换。
fn catalog_with(messages: &[(&str, &str)]) -> Catalog {
    let messages = Builtin::new(messages).unwrap();
    crate::fly::i18n::catalog_builder()
        .unwrap()
        .override_sources(&messages.sources())
        .unwrap()
        .build()
}

#[test]
fn the_catalog_holds_built_in_and_application_locales() {
    let catalog = catalog_with(&[]);
    assert_eq!(catalog.locales(), [Locale::en(), hi(), zh()]);
    assert_eq!(catalog.message(&zh(), "fly-save"), "保存");
    assert_eq!(catalog.message(&zh(), "sdui-search"), "搜索");

    let french = catalog_with(&[
        ("fr", "fly-save = Enregistrer\napp-title = Commandes"),
        ("zh-cn", "app-title = 订单"),
    ]);
    let fr = Locale::parse("fr").unwrap();
    assert_eq!(french.locales(), [Locale::en(), fr.clone(), hi(), zh()]);
    assert_eq!(french.message(&fr, "fly-save"), "Enregistrer");
    assert_eq!(french.message(&fr, "app-title"), "Commandes");
    assert_eq!(french.message(&zh(), "app-title"), "订单");
    assert_eq!(french.message(&zh(), "fly-save"), "保存");

    let overridden = catalog_with(&[("en", "fly-save = Store"), ("zh-CN", "sdui-search = 查找")]);
    assert_eq!(overridden.message(&Locale::en(), "fly-save"), "Store");
    assert_eq!(overridden.message(&Locale::en(), "fly-cancel"), "Cancel");
    assert_eq!(overridden.message(&zh(), "sdui-search"), "查找");
    assert_eq!(overridden.message(&zh(), "fly-save"), "保存");

    let clash = Builtin::new(&[
        ("en", "app-title = Orders"),
        ("en", "app-title = Shipments"),
    ]);
    assert!(matches!(clash.err(), Some(I18nError::Duplicate { .. })));
    assert!(Builtin::new(&[("not a tag!", "app-title = x")]).is_err());
}

fn localized_notes() -> (LivecellRuntime, Viewer) {
    localized_runtime(Notes::seed())
}

fn localized_runtime(notes: Notes) -> (LivecellRuntime, Viewer) {
    localized_in(&[], notes)
}

/// 目录里的每种语言都可协商，第三种语言只由应用 FTL 提供。
fn localized_in(messages: &[(&str, &str)], notes: Notes) -> (LivecellRuntime, Viewer) {
    let viewer = Viewer::authenticated("alice");
    notes.require_viewer(viewer.clone());
    let runtime = LivecellRuntime::default();
    let catalog = catalog_with(messages);
    let supported = catalog.locales();
    panel().resource(notes).register(&runtime).unwrap();
    runtime.i18n(catalog, Locale::en(), supported).unwrap();
    (runtime, viewer)
}

#[tokio::test]
async fn resource_pages_render_built_in_texts_in_the_negotiated_locale() {
    let (runtime, viewer) = localized_notes();
    let create = runtime
        .mount_localized("/admin/notes/create", None, viewer.clone(), None, zh())
        .await
        .unwrap();
    let html = create.html.__rendered();
    assert!(html.contains(">创建<"), "{html}");
    assert!(html.contains(">取消<"), "{html}");
    assert!(!html.contains(">Cancel<"), "{html}");

    let english = runtime
        .mount_localized("/admin/notes/create", None, viewer, None, Locale::en())
        .await
        .unwrap();
    let html = english.html.__rendered();
    assert!(html.contains(">Create<"), "{html}");
    assert!(html.contains(">Cancel<"), "{html}");
}

/// Panel 骨架带一条首屏隐藏、跟随 page locale 的 SDUI 断线提示条；命令失败通知的文案由 page root 给出，骨架不再重复写。
#[tokio::test]
async fn the_panel_shell_carries_the_offline_banner_and_no_failure_copy() {
    let (runtime, viewer) = localized_notes();
    for (locale, offline) in [
        (zh(), "与服务器的连接已中断"),
        (Locale::en(), "Connection to the server lost"),
    ] {
        let page = runtime
            .mount_localized("/admin/notes/create", None, viewer.clone(), None, locale)
            .await
            .unwrap();
        let html = page.html.__rendered();
        let class = html
            .find("\"kxed-offline-notice\"")
            .expect("offline banner");
        let start = html[..class].rfind('<').unwrap();
        let tag = &html[start..class + html[class..].find('>').unwrap()];
        assert!(tag.contains("data-livecell-offline"), "{tag}");
        assert!(tag.contains(" hidden"), "{tag}");
        assert!(html.contains(offline), "{html}");
        assert!(!html.contains("data-livecell-command-failed-"), "{html}");
    }
}

/// 资源名按 page locale 取 `localized_*_label`：导航、页头、新建按钮与新建页标题都跟着换，路由仍用 `plural_label`。
#[tokio::test]
async fn resource_labels_follow_the_negotiated_locale() {
    let (runtime, viewer) = localized_notes();
    let list = runtime
        .mount_localized("/admin/notes", None, viewer.clone(), None, zh())
        .await
        .unwrap();
    let html = list.html.__rendered();
    assert!(html.contains(">便签<"), "{html}");
    assert!(html.contains("新建 便签"), "{html}");
    assert!(!html.contains(">Notes<"), "{html}");
    let create = runtime
        .mount_localized("/admin/notes/create", None, viewer.clone(), None, zh())
        .await
        .unwrap();
    assert_eq!(create.chrome.title.as_deref(), Some("新建 便签 · admin"));

    let english = runtime
        .mount_localized("/admin/notes", None, viewer, None, Locale::en())
        .await
        .unwrap();
    let html = english.html.__rendered();
    assert!(html.contains(">Notes<"), "{html}");
    assert!(html.contains("New Note"), "{html}");
}

/// 应用目录替换的内置文案也进入 mount 期页头与事件里的通知，不只 render 期的组件文案。
#[tokio::test]
async fn application_overrides_reach_mount_headings_and_event_notifications() {
    let messages = [(
        "zh-CN",
        "fly-create-heading = 写一条{ $resource }\nfly-deleted = { $resource }已移除",
    )];
    let (runtime, viewer) = localized_in(&messages, Notes::seed());
    let create = runtime
        .mount_localized("/admin/notes/create", None, viewer.clone(), None, zh())
        .await
        .unwrap();
    assert_eq!(create.chrome.title.as_deref(), Some("写一条便签 · admin"));

    let mut list = runtime
        .test_localized("/admin/notes", viewer, zh())
        .await
        .unwrap();
    let deleted = list
        .call(ACTION_DELETE, [serde_json::json!("1")])
        .await
        .unwrap();
    let effects = serde_json::to_string(&deleted.effects).unwrap();
    assert!(effects.contains("便签已移除"), "{effects}");
}

#[tokio::test]
async fn validation_errors_follow_the_locale_negotiated_at_mount() {
    let (runtime, viewer) = localized_notes();
    for (locale, expected) in [(zh(), "不能为空"), (Locale::en(), "is required")] {
        let mut create = runtime
            .test_localized("/admin/notes/create", viewer.clone(), locale)
            .await
            .unwrap();
        let rejected = create.submit(ACTION_SAVE).await.unwrap();
        let effects = serde_json::to_string(&rejected.effects).unwrap();
        assert!(effects.contains(expected), "{effects}");
    }
}

/// 事件期校验与 render 同一查找顺序：应用为 en 改写、为 ja 补齐的 `sdui-rule-required`
/// 进入新建、编辑与动作表单提交后的字段错误，应用没写的 zh-CN 仍取内置文案。
#[tokio::test]
async fn application_rule_messages_reach_submitted_form_errors() {
    let notes = Notes::seed();
    notes.allow_action("add_note", None, true);
    let messages = [
        ("en", "sdui-rule-required = :attribute must be filled"),
        ("ja", "sdui-rule-required = :attributeを入力してください"),
    ];
    let (runtime, viewer) = localized_in(&messages, notes);
    let ja = Locale::parse("ja").unwrap();
    for (locale, expected) in [
        (Locale::en(), "must be filled"),
        (ja, "を入力してください"),
        (zh(), "不能为空"),
    ] {
        let submissions = [
            ("/admin/notes/create", false, ACTION_SAVE),
            ("/admin/notes/1/edit", true, ACTION_SAVE),
            ("/admin/notes", false, "$resource.action.add_note"),
        ];
        for (path, clear_title, submit) in submissions {
            let mut page = runtime
                .test_localized(path, viewer.clone(), locale.clone())
                .await
                .unwrap();
            if clear_title {
                page.set("field:title", "");
            }
            let rejected = page.submit(submit).await.unwrap();
            let effects = serde_json::to_string(&rejected.effects).unwrap();
            assert!(effects.contains(expected), "{locale} {path}: {effects}");
        }
    }
}

#[tokio::test]
async fn built_in_access_denials_render_in_the_negotiated_locale() {
    let notes = Notes::seed();
    notes.set_access(ResourceAccess::default());
    let (runtime, viewer) = localized_runtime(notes);
    let page = runtime
        .mount_localized("/admin/notes/1", None, viewer.clone(), None, zh())
        .await
        .unwrap();
    let html = page.html.__rendered();
    assert!(html.contains("你没有查看或修改这类记录的权限"), "{html}");
    assert!(
        !html.contains("permission to view or change these records"),
        "{html}"
    );
    let english = runtime
        .mount_localized("/admin/notes/1", None, viewer, None, Locale::en())
        .await
        .unwrap();
    assert!(english
        .html
        .__rendered()
        .contains("permission to view or change these records"));
}

#[tokio::test]
async fn a_denied_panel_explains_itself_in_the_negotiated_locale() {
    let runtime = counters(Arc::new(Access::default()), Arc::default(), Arc::default());
    runtime
        .i18n(catalog_with(&[]), Locale::en(), vec![Locale::en(), zh()])
        .unwrap();
    let viewer = Viewer::authenticated("alice").with_tenant("alpha");
    let denied = runtime
        .mount_localized("/t/alpha/work", None, viewer, None, zh())
        .await;
    assert!(matches!(
        denied,
        Err(MountError::Component(error))
            if error.kind() == LiveErrorKind::Forbidden && error.message() == "无权访问此后台"
    ));
}

#[tokio::test]
async fn panel_locale_switcher_renders_current_short_label_and_cookie_metadata() {
    let viewer = Viewer::authenticated("alice");
    let notes = Notes::seed();
    notes.require_viewer(viewer.clone());
    let runtime = LivecellRuntime::default();
    let catalog = catalog_with(&[]);
    let supported = catalog.locales();
    panel()
        .locale_switcher(LocaleSwitcher::new().app_slug("ops"))
        .resource(notes)
        .register(&runtime)
        .unwrap();
    runtime.i18n(catalog, zh(), supported).unwrap();

    let zh_page = runtime
        .mount_localized("/admin/notes", None, viewer.clone(), None, zh())
        .await
        .unwrap();
    let zh_html = zh_page.html.__rendered();
    assert!(zh_html.contains("kxed-locale-switch-trigger"), "{zh_html}");
    assert!(zh_html.contains(">中文<"), "{zh_html}");
    assert!(zh_html.contains("语言：简体中文"), "{zh_html}");
    assert!(
        zh_html.contains("data-kxed-locale-cookie=\"ops_locale\""),
        "{zh_html}"
    );

    let en_page = runtime
        .mount_localized("/admin/notes", None, viewer, None, Locale::en())
        .await
        .unwrap();
    let en_html = en_page.html.__rendered();
    assert!(en_html.contains(">EN<"), "{en_html}");
    assert!(en_html.contains("Language: English"), "{en_html}");
}
