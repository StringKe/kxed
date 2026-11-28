//! `Panel::authorized_page` 按 viewer 裁剪导航条目：拒绝时隐藏，裁决失败时整次导航失败，卡住时到期隐藏。

use super::{Access, Counter};
use crate::panel::Panel;
use kxed_livecell_sdui::{LiveErrorKind, LivecellRuntime, MountError, Viewer};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

const SETTINGS: &str = "href=\"/admin/settings\"";

fn work() -> Counter {
    Counter {
        calls: Arc::default(),
        drops: Arc::default(),
    }
}

fn runtime_with<A, Fut>(authorize: A) -> LivecellRuntime
where
    A: Fn(Viewer) -> Fut + Send + Sync + 'static,
    Fut: std::future::Future<Output = Result<bool, String>> + Send + 'static,
{
    let runtime = LivecellRuntime::default();
    Panel::new("admin", "/admin", Arc::new(Access(AtomicBool::new(true))))
        .page("work", "Workbench", work)
        .authorized_page("settings", "Settings", work, authorize)
        .register(&runtime)
        .unwrap();
    runtime
}

async fn work_page(runtime: &LivecellRuntime) -> Result<String, MountError> {
    let page = runtime
        .mount("/admin/work", None, Viewer::authenticated("alice"))
        .await?;
    Ok(page.html.__rendered().to_string())
}

#[tokio::test]
async fn the_entry_follows_the_viewer_decision() {
    let shown = runtime_with(|viewer| async move { Ok(viewer.subject() == Some("alice")) });
    let html = work_page(&shown).await.unwrap();
    assert!(html.contains(SETTINGS), "{html}");

    let hidden = runtime_with(|_| async { Ok(false) });
    let html = work_page(&hidden).await.unwrap();
    assert!(!html.contains(SETTINGS), "{html}");
    assert!(html.contains("href=\"/admin/work\""), "{html}");
}

/// 裁决本身失败不静默隐藏：与 Resource 列表可见性的可重试故障一样，mount 回可重试的 Unavailable。
#[tokio::test]
async fn a_failed_decision_fails_the_navigation() {
    let runtime = runtime_with(|_| async { Err("role store is down".to_string()) });
    let mounted = work_page(&runtime).await;
    assert!(
        matches!(&mounted, Err(MountError::Component(error)) if error.kind() == LiveErrorKind::Unavailable),
        "{:?}",
        mounted.err()
    );
}

/// 一直不返回的判定按导航期限到期隐藏这一条，其余页面照常出页。
#[tokio::test(start_paused = true)]
async fn a_stalled_decision_hides_only_its_entry() {
    let runtime = runtime_with(|_| std::future::pending::<Result<bool, String>>());
    let html = work_page(&runtime).await.unwrap();
    assert!(!html.contains(SETTINGS), "{html}");
    assert!(html.contains("href=\"/admin/work\""), "{html}");
}
