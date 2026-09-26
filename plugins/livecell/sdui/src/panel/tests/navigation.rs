//! 导航解析的顺序与并发合同：`parent` 嵌套不依赖声明顺序，裁决按层级并发发起。

use super::{admin_navigation, DenyPrefix};
use crate::panel::navigation::{NavigationAccess, NavigationAccessFuture};
use crate::panel::{Navigation, NavigationItem};
use crate::{ClosureCtx, Viewer};
use std::sync::atomic::{AtomicUsize, Ordering};

fn labels(items: &[crate::panel::navigation::ResolvedItem]) -> Vec<String> {
    items
        .iter()
        .map(|item| item.label_text(&ClosureCtx::empty()))
        .collect()
}

fn out_of_order() -> Navigation {
    Navigation::new().items([
        NavigationItem::make("Admin", "/admin").key("a"),
        NavigationItem::make("Grants", "/admin/roles/grants")
            .key("c")
            .parent("b"),
        NavigationItem::make("Roles", "/admin/roles")
            .key("b")
            .parent("a"),
    ])
}

#[test]
fn a_child_declared_before_its_parent_still_nests_under_it() {
    let tree = out_of_order().resolve_public("/");
    let top = tree.groups()[0].items();
    assert_eq!(labels(top), ["Admin"]);
    assert_eq!(labels(top[0].children()), ["Roles"]);
    assert_eq!(labels(top[0].children()[0].children()), ["Grants"]);
}

#[tokio::test]
async fn a_denied_parent_takes_descendants_declared_before_it_along() {
    let tree = out_of_order()
        .resolve(&DenyPrefix("/admin"), &Viewer::authenticated("alice"), "/")
        .await;
    assert!(tree.is_empty());
}

#[test]
fn siblings_keep_their_declaration_order_whatever_the_parent_position() {
    let tree = Navigation::new()
        .items([
            NavigationItem::make("First", "/p/first").parent("p"),
            NavigationItem::make("Parent", "/p").key("p"),
            NavigationItem::make("Second", "/p/second").parent("p"),
        ])
        .resolve_public("/");
    let parent = &tree.groups()[0].items()[0];
    assert_eq!(labels(parent.children()), ["First", "Second"]);
}

#[test]
fn a_parent_cycle_leaves_its_members_at_the_top_level() {
    let tree = Navigation::new()
        .items([
            NavigationItem::make("Left", "/left").key("l").parent("r"),
            NavigationItem::make("Right", "/right").key("r").parent("l"),
        ])
        .resolve_public("/");
    assert_eq!(labels(tree.groups()[0].items()), ["Left", "Right"]);
}

/// 记录同时在途的裁决数。每次裁决让出一次调度，顺序 await 时在途数永远是 1。
#[derive(Default)]
struct Overlap {
    current: AtomicUsize,
    peak: AtomicUsize,
    calls: AtomicUsize,
}

impl NavigationAccess for Overlap {
    fn allows<'a>(&'a self, _url: &'a str, _viewer: &'a Viewer) -> NavigationAccessFuture<'a> {
        Box::pin(async move {
            self.calls.fetch_add(1, Ordering::SeqCst);
            let now = self.current.fetch_add(1, Ordering::SeqCst) + 1;
            self.peak.fetch_max(now, Ordering::SeqCst);
            tokio::task::yield_now().await;
            self.current.fetch_sub(1, Ordering::SeqCst);
            true
        })
    }
}

#[tokio::test]
async fn independent_decisions_are_in_flight_together() {
    let access = Overlap::default();
    let tree = admin_navigation()
        .resolve(&access, &Viewer::authenticated("alice"), "/")
        .await;
    assert_eq!(tree.groups().len(), 2);
    // Orders、Customers 与 Users 同层并发；Roles 等 Users 放行后才问，Docs 是公开条目。
    assert_eq!(access.peak.load(Ordering::SeqCst), 3);
    assert_eq!(access.calls.load(Ordering::SeqCst), 4);
}
