//! 页面打开之后列表权限暂时没能确认：那个 Resource 整组不出现，结果末尾有一条不点名的「部分结果可能缺失」说明。

use super::{group, panel, panel_with, search, viewer, Shelf};
use crate::panel::PanelAccess;
use kxed_livecell_sdui::{LivecellRuntime, MountedPage, Viewer};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

const INCOMPLETE: &str = "Some results may be missing";

/// 搜索结果面板的那一段：整页 morph 里导航照常列出 Resource 名字，断言只看面板。
async fn results(runtime: &LivecellRuntime, page: &MountedPage) -> String {
    let html = search(runtime, page, "alpha").await;
    let start = html
        .find("id=\"kxed-search-fly-global-panel\"")
        .expect("search panel");
    let end = start + html[start..].find("</header>").expect("topbar end");
    html[start..end].to_string()
}

#[tokio::test]
async fn global_search_says_results_may_be_missing_without_naming_the_undecided_resource() {
    let first = Shelf::<1>::of(&["Alpha one"]);
    let second = Shelf::<2>::of(&["Alpha secret"]);
    let third = Shelf::<3>::of(&["Alpha three"]);
    let runtime = panel(&first, &second, &third);
    let page = runtime
        .mount("/t/alpha/work", None, viewer())
        .await
        .unwrap();
    // 事件先重做导航裁决（放行），随后搜索的那次列表权限查询遇到故障。
    second.data().lists_before_outage = Some(1);

    let html = results(&runtime, &page).await;
    assert!(
        html.contains(&group("Shelf 1")) && html.contains(&group("Shelf 3")),
        "{html}"
    );
    let notice = html
        .find(&group(INCOMPLETE))
        .expect("the incomplete notice");
    assert!(html.find("Alpha three").unwrap() < notice, "{html}");
    assert!(html.contains("Access to some lists could not be confirmed"));
    assert!(
        !html.contains("Shelf 2"),
        "the notice names no Resource: {html}"
    );
    assert!(!html.contains("Alpha secret"));
    assert_eq!(
        second.data().searches,
        0,
        "an undecided Resource is not queried"
    );
    assert_eq!(html.matches("role=\"option\"").count(), 2);
}

#[tokio::test]
async fn global_search_without_undecided_resources_has_no_notice() {
    let first = Shelf::<1>::of(&["Alpha one"]);
    let (second, third) = (Shelf::<2>::default(), Shelf::<3>::default());
    second.data().listed = false;
    let runtime = panel(&first, &second, &third);
    let page = runtime
        .mount("/t/alpha/work", None, viewer())
        .await
        .unwrap();

    let html = results(&runtime, &page).await;
    assert!(
        html.contains("Alpha one") && !html.contains(INCOMPLETE),
        "{html}"
    );
}

/// `down` 打开后，只裁决 Resource 列表地址的那一批（搜索准入）失败，带当前页的导航裁决照常放行。
#[derive(Default)]
struct Flaky {
    down: AtomicBool,
}

impl PanelAccess for Flaky {
    async fn allows(&self, _: &str, _: &Viewer, _: &str) -> Result<bool, String> {
        Ok(true)
    }

    async fn allows_paths(
        &self,
        _: &str,
        _: &Viewer,
        paths: &[String],
    ) -> Result<Vec<bool>, String> {
        let navigation = paths.iter().any(|path| path == "/t/alpha/work");
        match self.down.load(Ordering::SeqCst) && !navigation {
            true => Err("policy store is down".to_string()),
            false => Ok(vec![true; paths.len()]),
        }
    }
}

/// Panel 准入本身裁决失败：没有分组可列，只剩那条说明，不显示「没有结果」。
#[tokio::test]
async fn global_search_reports_missing_results_when_the_panel_access_fails() {
    let first = Shelf::<1>::of(&["Alpha one"]);
    let (second, third) = (Shelf::<2>::default(), Shelf::<3>::default());
    let access = Arc::new(Flaky::default());
    let runtime = panel_with(access.clone(), &first, &second, &third);
    let page = runtime
        .mount("/t/alpha/work", None, viewer())
        .await
        .unwrap();
    access.down.store(true, Ordering::SeqCst);

    let html = results(&runtime, &page).await;
    assert!(html.contains(&group(INCOMPLETE)), "{html}");
    assert!(!html.contains("Shelf 1") && !html.contains("policy store"));
    assert_eq!(first.data().searches, 0);
}
