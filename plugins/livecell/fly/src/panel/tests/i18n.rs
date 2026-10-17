//! Panel 的目录：装下内置与应用 FTL 的全部语言，页面按 mount 协商出的 locale 渲染。

use super::{counters, Access};
use crate::panel::Panel;
use crate::resource::tests::{call, message, support::Notes};
use crate::{ResourceAccess, ACTION_SAVE};
use kxed_livecell_sdui::{I18nError, LiveErrorKind, LivecellRuntime, Locale, MountError, Viewer};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

fn panel() -> Panel {
    Panel::new("admin", "/admin", Arc::new(Access(AtomicBool::new(true))))
}

fn zh() -> Locale {
    Locale::parse("zh-CN").unwrap()
}

#[test]
fn the_catalog_holds_built_in_and_application_locales() {
    let catalog = panel().build_catalog().unwrap();
    assert_eq!(catalog.locales(), [Locale::en(), zh()]);
    assert_eq!(catalog.message(&zh(), "fly-save"), "保存");
    assert_eq!(catalog.message(&zh(), "sdui-search"), "搜索");

    let french = panel()
        .catalog("fr", "fly-save = Enregistrer\napp-title = Commandes")
        .catalog("zh-cn", "app-title = 订单")
        .build_catalog()
        .unwrap();
    let fr = Locale::parse("fr").unwrap();
    assert_eq!(french.locales(), [Locale::en(), fr.clone(), zh()]);
    assert_eq!(french.message(&fr, "fly-save"), "Enregistrer");
    assert_eq!(french.message(&fr, "app-title"), "Commandes");
    assert_eq!(french.message(&zh(), "app-title"), "订单");
    assert_eq!(french.message(&zh(), "fly-save"), "保存");

    let clash = panel().catalog("en", "fly-save = Store").build_catalog();
    assert!(
        matches!(clash, Err(I18nError::Duplicate { .. })),
        "{clash:?}"
    );
    let invalid = panel()
        .catalog("not a tag!", "app-title = x")
        .build_catalog();
    assert!(invalid.is_err());
}

fn localized_notes() -> (LivecellRuntime, Viewer) {
    localized(Notes::seed())
}

fn localized(notes: Notes) -> (LivecellRuntime, Viewer) {
    let viewer = Viewer::authenticated("alice");
    notes.require_viewer(viewer.clone());
    let runtime = LivecellRuntime::default();
    let panel = panel();
    let catalog = panel.build_catalog().unwrap();
    panel
        .resource(move || notes.clone())
        .register(&runtime)
        .unwrap();
    runtime
        .i18n(catalog, Locale::en(), vec![Locale::en(), zh()])
        .unwrap();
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

/// Panel 骨架带一条首屏隐藏的断线提示条，并在根上写好命令失败通知的文案，两者都跟随 page locale。
#[tokio::test]
async fn the_panel_shell_carries_the_offline_banner_and_failure_copy() {
    let (runtime, viewer) = localized_notes();
    for (locale, offline, failed) in [
        (zh(), "与服务器的连接已中断", "操作没有完成"),
        (
            Locale::en(),
            "Connection to the server lost",
            "The action did not complete",
        ),
    ] {
        let page = runtime
            .mount_localized("/admin/notes/create", None, viewer.clone(), None, locale)
            .await
            .unwrap();
        let html = page.html.__rendered();
        let class = html.find("\"kxed-fly-offline\"").expect("offline banner");
        let start = html[..class].rfind('<').unwrap();
        let tag = &html[start..class + html[class..].find('>').unwrap()];
        assert!(tag.contains("data-livecell-offline"), "{tag}");
        assert!(tag.contains(" hidden"), "{tag}");
        assert!(html.contains(offline), "{html}");
        assert!(
            html.contains(&format!("data-livecell-failed-title=\"{failed}\"")),
            "{html}"
        );
        for copy in ["message", "retry", "dismiss"] {
            assert!(
                html.contains(&format!("data-livecell-failed-{copy}=")),
                "{html}"
            );
        }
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
    assert!(html.contains("新建便签"), "{html}");
    assert!(!html.contains(">Notes<"), "{html}");
    let create = runtime
        .mount_localized("/admin/notes/create", None, viewer.clone(), None, zh())
        .await
        .unwrap();
    assert_eq!(create.chrome.title.as_deref(), Some("新建便签"));

    let english = runtime
        .mount_localized("/admin/notes", None, viewer, None, Locale::en())
        .await
        .unwrap();
    let html = english.html.__rendered();
    assert!(html.contains(">Notes<"), "{html}");
    assert!(html.contains("New Note"), "{html}");
}

#[tokio::test]
async fn validation_errors_follow_the_locale_negotiated_at_mount() {
    let (runtime, viewer) = localized_notes();
    for (locale, expected) in [(zh(), "不能为空"), (Locale::en(), "is required")] {
        let create = runtime
            .mount_localized("/admin/notes/create", None, viewer.clone(), None, locale)
            .await
            .unwrap();
        let save = vec![call(ACTION_SAVE, Vec::new())];
        let rejected = runtime
            .handle(
                message(&create, "save", create.revision, vec![], save),
                &viewer,
            )
            .await
            .unwrap();
        let effects = serde_json::to_string(&rejected.effects).unwrap();
        assert!(effects.contains(expected), "{effects}");
    }
}

#[tokio::test]
async fn built_in_access_denials_render_in_the_negotiated_locale() {
    let notes = Notes::seed();
    notes.set_access(ResourceAccess::default());
    let (runtime, viewer) = localized(notes);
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
        .i18n(
            panel().build_catalog().unwrap(),
            Locale::en(),
            vec![Locale::en(), zh()],
        )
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
