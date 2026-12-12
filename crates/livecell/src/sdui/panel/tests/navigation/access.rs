//! 导航批量裁决、并发在途与异步可见性测试。

use super::labels;
use crate::sdui::panel::navigation::NavigationAccess;
use crate::sdui::panel::tests::{admin_navigation, DenyPrefix};
use crate::sdui::panel::{Navigation, NavigationGroup, NavigationItem};
use crate::sdui::Viewer;
use std::future::Ready;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

#[tokio::test]
async fn nested_groups_share_one_access_batch_and_drop_empty_subgroups() {
    let access = Batch::default();
    let tree = Navigation::new()
        .group(
            NavigationGroup::make("Platform")
                .key("platform")
                .group(
                    NavigationGroup::make("Restricted")
                        .key("restricted")
                        .item(NavigationItem::make("Users", "/admin/users")),
                )
                .group(
                    NavigationGroup::make("Allowed")
                        .key("allowed")
                        .item(NavigationItem::make("Billing", "/billing")),
                ),
        )
        .resolve(&access, &Viewer::authenticated("alice"), "/")
        .await
        .expect("navigation resolves");
    assert_eq!(access.batches.load(Ordering::SeqCst), 1);
    let platform = &tree.groups()[0];
    assert_eq!(platform.groups().len(), 1);
    assert_eq!(platform.groups()[0].group_key(), "allowed");
}

/// 记录同时在途的裁决数。每次裁决让出一次调度，顺序 await 时在途数永远是 1。
#[derive(Default)]
struct Overlap {
    current: AtomicUsize,
    peak: AtomicUsize,
    calls: AtomicUsize,
}

impl NavigationAccess for Overlap {
    async fn allows(&self, _url: &str, _viewer: &Viewer) -> Result<bool, String> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let now = self.current.fetch_add(1, Ordering::SeqCst) + 1;
        self.peak.fetch_max(now, Ordering::SeqCst);
        tokio::task::yield_now().await;
        self.current.fetch_sub(1, Ordering::SeqCst);
        Ok(true)
    }
}

#[tokio::test]
async fn independent_decisions_are_in_flight_together() {
    let access = Overlap::default();
    let tree = admin_navigation()
        .resolve(&access, &Viewer::authenticated("alice"), "/")
        .await
        .expect("navigation resolves");
    assert_eq!(tree.groups().len(), 2);
    // 整棵树同批裁决：Orders、Customers、Users 与 Roles 一起在途，Docs 是公开条目不问。
    assert_eq!(access.peak.load(Ordering::SeqCst), 4);
    assert_eq!(access.calls.load(Ordering::SeqCst), 4);
}

/// 覆盖 `allows_all` 的宿主：记录批次数与收到的目标，按前缀拒绝，可注入失败或错位的结果条数。
#[derive(Default)]
struct Batch {
    batches: AtomicUsize,
    urls: Mutex<Vec<String>>,
    fail: bool,
    short: bool,
}

impl NavigationAccess for Batch {
    async fn allows(&self, _url: &str, _viewer: &Viewer) -> Result<bool, String> {
        Err("allows_all must be the only entry".to_string())
    }

    async fn allows_all(&self, urls: &[String], _viewer: &Viewer) -> Result<Vec<bool>, String> {
        self.batches.fetch_add(1, Ordering::SeqCst);
        self.urls.lock().unwrap().extend(urls.iter().cloned());
        if self.fail {
            return Err("authz unavailable".to_string());
        }
        let mut grants: Vec<bool> = urls
            .iter()
            .map(|url| !url.starts_with("/admin/users"))
            .collect();
        if self.short {
            grants.pop();
        }
        Ok(grants)
    }
}

#[tokio::test]
async fn one_resolve_is_one_batch_and_denied_parents_still_drop_their_subtree() {
    let access = Batch::default();
    let tree = admin_navigation()
        .resolve(&access, &Viewer::authenticated("alice"), "/")
        .await
        .expect("navigation resolves");
    assert_eq!(access.batches.load(Ordering::SeqCst), 1);
    assert_eq!(
        *access.urls.lock().unwrap(),
        [
            "/customers",
            "/orders",
            "/admin/users",
            "/admin/users/roles"
        ]
    );
    let admin = &tree.groups()[1];
    assert_eq!(labels(admin.items()), ["Docs"]);
}

#[tokio::test]
async fn a_failed_or_mismatched_batch_ends_resolve_with_an_error() {
    let failing = Batch {
        fail: true,
        ..Batch::default()
    };
    let error = admin_navigation()
        .resolve(&failing, &Viewer::authenticated("alice"), "/")
        .await
        .err();
    assert_eq!(error.as_deref(), Some("authz unavailable"));

    let short = Batch {
        short: true,
        ..Batch::default()
    };
    let error = admin_navigation()
        .resolve(&short, &Viewer::authenticated("alice"), "/")
        .await
        .err();
    assert!(error.is_some_and(|error| error.contains("mismatched decision count")));
}

fn visibility(
    calls: Arc<AtomicUsize>,
    outcome: Result<bool, &'static str>,
) -> impl Fn(Viewer) -> Ready<Result<bool, String>> + Send + Sync + 'static {
    move |_viewer| {
        calls.fetch_add(1, Ordering::SeqCst);
        std::future::ready(outcome.map_err(str::to_string))
    }
}

#[tokio::test]
async fn async_visibility_runs_only_for_granted_items_and_its_errors_fail_resolve() {
    let calls = Arc::new(AtomicUsize::new(0));
    let navigation = |outcome| {
        Navigation::new().items([
            NavigationItem::make("Orders", "/orders")
                .authorize_with(visibility(calls.clone(), outcome)),
            NavigationItem::make("Users", "/admin/users")
                .authorize_with(visibility(calls.clone(), outcome)),
            NavigationItem::make("Roles", "/admin/users/roles")
                .parent("/admin/users")
                .authorize_with(visibility(calls.clone(), outcome)),
            NavigationItem::make("Docs", "/docs"),
        ])
    };
    let viewer = Viewer::authenticated("alice");

    let hidden = navigation(Ok(false))
        .resolve(&DenyPrefix("/admin"), &viewer, "/")
        .await
        .expect("navigation resolves");
    assert_eq!(labels(hidden.groups()[0].items()), ["Docs"]);
    // Users 被拒，它与子项 Roles 的可见性回调都不该被调用。
    assert_eq!(calls.swap(0, Ordering::SeqCst), 1);

    let shown = navigation(Ok(true))
        .resolve(&DenyPrefix("/admin"), &viewer, "/")
        .await
        .expect("navigation resolves");
    assert_eq!(labels(shown.groups()[0].items()), ["Orders", "Docs"]);

    let error = navigation(Err("visibility failed"))
        .resolve(&DenyPrefix("/admin"), &viewer, "/")
        .await;
    assert_eq!(error.err().as_deref(), Some("visibility failed"));
    // resolve_public 不求值异步可见性。
    calls.store(0, Ordering::SeqCst);
    let public = navigation(Ok(false)).resolve_public("/");
    assert_eq!(
        labels(public.groups()[0].items()),
        ["Orders", "Users", "Docs"]
    );
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}
