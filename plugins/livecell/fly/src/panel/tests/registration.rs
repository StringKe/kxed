//! 注册：Resource 路由与写入保留 Panel 租户，重复路径与未绑定的租户参数让注册失败。

use super::{Access, Counter};
use crate::panel::Panel;
use crate::resource::tests::{call, message, support::Notes, update};
use crate::{ResourceAccess, ACTION_SAVE};
use kxed_livecell_sdui::{LivecellRuntime, MountError, Viewer};
use serde_json::json;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

#[tokio::test]
async fn resource_routes_and_writes_retain_the_panel_tenant() {
    let access = Arc::new(Access(AtomicBool::new(true)));
    let notes = Notes::seed();
    let viewer = Viewer::authenticated("alice").with_tenant("alpha");
    notes.require_viewer(viewer.clone());
    let runtime = LivecellRuntime::default();
    let resource = notes.clone();
    Panel::new("admin", "/t/{tenant}", access)
        .tenant_parameter("tenant")
        .resource(move || resource.clone())
        .register(&runtime)
        .unwrap();
    let list = runtime
        .mount("/t/alpha/notes", None, viewer.clone())
        .await
        .unwrap();
    assert!(list.html.__rendered().contains("/t/alpha/notes/1/edit"));
    let create = runtime
        .mount("/t/alpha/notes/create", None, viewer.clone())
        .await
        .unwrap();
    runtime
        .handle(
            message(
                &create,
                "save",
                0,
                vec![update("field:title", json!("Scoped note"))],
                vec![call(ACTION_SAVE, vec![])],
            ),
            &viewer,
        )
        .await
        .unwrap();
    assert_eq!(notes.titles(), ["First note", "Second note", "Scoped note"]);
    notes.set_access(ResourceAccess::none());
    let denied = runtime.mount("/t/alpha/notes", None, viewer).await.unwrap();
    assert!(!denied.html.__rendered().contains("Scoped note"));
    assert!(!denied.html.__rendered().contains("href=\"/t/alpha/notes\""));
}

#[test]
fn duplicate_paths_and_unbound_tenant_parameters_fail_registration() {
    let runtime = LivecellRuntime::default();
    let page = || Counter {
        calls: Arc::default(),
        drops: Arc::default(),
    };
    assert!(matches!(
        Panel::new("admin", "/admin", Arc::new(Access::default()))
            .page("work", "Work", page)
            .page("work", "Again", page)
            .register(&runtime),
        Err(MountError::DuplicatePath(_))
    ));
    assert!(matches!(
        Panel::new("admin", "/admin", Arc::new(Access::default()))
            .tenant_parameter("tenant")
            .page("work", "Work", page)
            .register(&runtime),
        Err(MountError::InvalidPath)
    ));
}
