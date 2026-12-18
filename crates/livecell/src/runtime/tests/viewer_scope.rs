//! 页面根节点上的身份标识：浏览器按它分开存草稿与标签栏记录，换账号后读不到上一个账号的。
use super::support::Counter;
use super::*;
use crate::Layout;
use std::sync::atomic::AtomicBool;

const KEY: [u8; 32] = [7; 32];

fn runtime(key: [u8; 32]) -> LivecellRuntime {
    let runtime = LivecellRuntime::default();
    runtime.set_viewer_scope_key(key).unwrap();
    runtime
        .page("/orders/new", || Counter {
            value: 0,
            dropped: Arc::new(AtomicBool::new(false)),
        })
        .unwrap();
    runtime
}

async fn scope(runtime: &LivecellRuntime, viewer: Viewer) -> Option<String> {
    runtime
        .mount("/orders/new", None, viewer)
        .await
        .unwrap()
        .viewer_scope
}

fn alice() -> Viewer {
    Viewer::authenticated("alice-1001")
        .with_guard("admin")
        .with_tenant("acme")
}

#[tokio::test]
async fn the_same_person_keeps_one_scope_across_sign_ins_nodes_and_restarts() {
    let first = scope(&runtime(KEY), alice().with_auth_session("session-a")).await;
    let again = scope(&runtime(KEY), alice().with_auth_session("session-b")).await;
    assert!(first.is_some());
    assert_eq!(
        first, again,
        "signing in again must find the author's draft"
    );
}

#[tokio::test]
async fn another_account_on_the_same_device_gets_a_different_scope() {
    let runtime = runtime(KEY);
    let own = scope(&runtime, alice()).await;
    let others = [
        Viewer::authenticated("bob-1002")
            .with_guard("admin")
            .with_tenant("acme"),
        Viewer::authenticated("alice-1001")
            .with_guard("admin")
            .with_tenant("globex"),
        Viewer::authenticated("alice-1001")
            .with_guard("user")
            .with_tenant("acme"),
        alice().with_impersonator("root"),
    ];
    for other in others {
        assert_ne!(scope(&runtime, other).await, own);
    }
}

#[tokio::test]
async fn the_scope_is_opaque_and_bound_to_the_server_key() {
    let own = scope(&runtime(KEY), alice()).await.unwrap();
    assert!(!own.contains("alice") && !own.contains("1001") && !own.contains("acme"));
    let rekeyed = scope(&runtime([8; 32]), alice()).await;
    assert_ne!(rekeyed.as_deref(), Some(own.as_str()));
}

#[tokio::test]
async fn the_page_root_carries_the_scope_only_for_a_signed_in_viewer() {
    let runtime = runtime(KEY);
    let signed_in = runtime.mount("/orders/new", None, alice()).await.unwrap();
    let html = Layout::new().document("t", &signed_in).to_html().unwrap();
    let scope = signed_in.viewer_scope.as_deref().unwrap();
    assert!(
        html.contains(&format!("data-livecell-viewer=\"{scope}\"")),
        "{html}"
    );

    let anonymous = runtime
        .mount("/orders/new", None, Viewer::anonymous())
        .await
        .unwrap();
    assert_eq!(anonymous.viewer_scope, None);
    let html = Layout::new().document("t", &anonymous).to_html().unwrap();
    assert!(!html.contains("data-livecell-viewer"), "{html}");
}
