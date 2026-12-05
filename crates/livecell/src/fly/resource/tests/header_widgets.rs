use super::support::Notes;
use crate::fly::resource::{ListPage, ResourceAccess, ACTION_DELETE};
use crate::sdui::{LivecellRuntime, Stat, StatWidget, Viewer, Widgets};
use serde_json::json;

#[tokio::test]
async fn list_page_header_summary_recomputes_with_active_filters_and_mutations() {
    let notes = Notes::seed();
    let runtime = LivecellRuntime::default();
    let page_notes = notes.clone();

    runtime
        .page("/notes", move || {
            ListPage::make(page_notes.clone()).header_summary(|resource, _viewer, query| {
                let titles = resource.titles();
                let search = query
                    .column_searches()
                    .get("title")
                    .map(String::as_str)
                    .unwrap_or_default()
                    .to_lowercase();
                let matched: Vec<_> = titles
                    .into_iter()
                    .filter(|title| search.is_empty() || title.to_lowercase().contains(&search))
                    .collect();
                let opening = 1000_i64;
                let inflow = (matched.len() as i64) * 250;
                let outflow = 50_i64;
                let closing = opening + inflow - outflow;
                async move {
                    Ok(vec![
                        Stat::make("Opening", opening.to_string()),
                        Stat::make("Inflow", format!("+{inflow}")),
                        Stat::make("Outflow", format!("-{outflow}")),
                        Stat::make("Closing", closing.to_string()),
                    ])
                }
            })
        })
        .unwrap();

    // 初始挂载：2 条记录 -> Opening 1000, Inflow +500, Outflow -50, Closing 1450。
    let mut list = runtime.test("/notes", Viewer::anonymous()).await.unwrap();
    list.assert_see("data-kxed-header-widgets=\"true\"")
        .assert_see("Opening")
        .assert_see("1000")
        .assert_see("+500")
        .assert_see("1450");

    // 交互修改列搜索筛选为 "First"：触发 TableEvent::Reload，汇总实时重算为 +250 / 1200。
    list.set("field:$table.notes.s_title", "First")
        .sync()
        .await
        .unwrap();
    list.assert_see("+250").assert_see("1200");

    // 清除筛选后恢复 2 条，再执行行删除 -> 剩余 1 条，汇总实时重算为 +250 / 1200。
    list.set("field:$table.notes.s_title", "")
        .sync()
        .await
        .unwrap();
    list.assert_see("+500").assert_see("1450");
    let deleted = list.call(ACTION_DELETE, [json!("1")]).await.unwrap();
    assert_eq!(deleted.error, None);
    list.assert_see("+250").assert_see("1200");
}

#[tokio::test]
async fn list_page_header_widgets_hide_when_access_denied() {
    let notes = Notes::seed();
    notes.set_access(ResourceAccess::none());
    let runtime = LivecellRuntime::default();
    let page_notes = notes.clone();

    runtime
        .page("/notes", move || {
            ListPage::make(page_notes.clone()).header_widgets(|_resource, _viewer, _query| {
                Box::pin(async move {
                    Ok(Widgets::make()
                        .widget(StatWidget::make().stat(Stat::make("Secret", "9999"))))
                })
            })
        })
        .unwrap();

    let denied = runtime
        .mount("/notes", None, Viewer::anonymous())
        .await
        .unwrap();
    assert!(
        !denied.html.__rendered().contains("Secret"),
        "{}",
        denied.html.__rendered()
    );
}
