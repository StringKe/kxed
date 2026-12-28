//! `in_toolbar` 的 Page 动作：列表页渲染在表格工具条右侧而不在页头，放行照常经 `authorize_action`，导出跳转带当前查询。

use crate::Effect;
use crate::fly::panel::{Panel, PanelAccess};
use crate::fly::resource::{
    ActionScope, ExportAction, ResourceAccess, ResourceAction, ResourceContract, ResourceError,
};
use crate::sdui::table::{MemoryRecords, RecordSource, TableQuery, TableState};
use crate::sdui::{LivecellRuntime, RecordPage, Schema, Table, TextColumn, TextInput, Viewer};
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

struct AllowAll;

impl PanelAccess for AllowAll {
    async fn allows(&self, _: &str, _: &Viewer, _: &str) -> Result<bool, String> {
        Ok(true)
    }
}

/// `TOOLBAR` 决定导出是否调用 `in_toolbar()`；页面动作 `sync` 始终留在页头。
#[derive(Clone)]
struct Ledger<const TOOLBAR: bool> {
    export_allowed: Arc<AtomicBool>,
}

impl<const TOOLBAR: bool> Ledger<TOOLBAR> {
    fn new(export_allowed: bool) -> Self {
        Self {
            export_allowed: Arc::new(AtomicBool::new(export_allowed)),
        }
    }
}

impl<const TOOLBAR: bool> ResourceContract for Ledger<TOOLBAR> {
    type Record = Value;
    type Id = u64;

    fn label() -> String {
        "Ledger".to_owned()
    }

    fn form() -> Schema {
        Schema::new().component(TextInput::make("title"))
    }

    fn table(state: &TableState) -> Table {
        Table::make(state)
            .searchable()
            .column(TextColumn::make("title").sortable().searchable())
    }

    fn actions(&self) -> Vec<ResourceAction> {
        let exports = [
            ExportAction::make(),
            ExportAction::with_format("xlsx", "Excel"),
        ];
        let sync = ResourceAction::new("sync", ActionScope::Page).configure(|a| a.label("Sync"));
        exports
            .into_iter()
            .map(|action| if TOOLBAR { action.in_toolbar() } else { action })
            .chain([sync])
            .collect()
    }

    async fn access(&self, _: &Viewer, _: Option<&u64>) -> Result<ResourceAccess, ResourceError> {
        Ok(ResourceAccess::all())
    }

    async fn authorize_action(
        &self,
        _: &Viewer,
        action: &str,
        _: Option<&u64>,
    ) -> Result<bool, ResourceError> {
        Ok(action != "export" || self.export_allowed.load(Ordering::SeqCst))
    }

    async fn list(&self, _: &Viewer, query: &TableQuery) -> Result<RecordPage, ResourceError> {
        let rows = [
            json!({"id": 1, "title": "Note 1"}),
            json!({"id": 2, "title": "Note 2"}),
        ];
        Ok(MemoryRecords::new(rows).load(query).await?)
    }
}

fn runtime<const TOOLBAR: bool>(resource: Ledger<TOOLBAR>) -> LivecellRuntime {
    let runtime = LivecellRuntime::default();
    Panel::new("admin", "/admin", Arc::new(AllowAll))
        .resource(resource)
        .register(&runtime)
        .expect("register panel");
    runtime
}

/// 页头是工具条之前的部分，工具条选项区到表体为止。
fn split(html: &str) -> (&str, &str) {
    let toolbar = html.find("kxed-table-toolbar\"").expect("toolbar");
    let options = html.find("kxed-table-toolbar-options").expect("options");
    let body = options + html[options..].find("<table").expect("table body");
    (&html[..toolbar], &html[options..body])
}

#[tokio::test]
async fn in_toolbar_exports_render_in_the_table_toolbar_and_leave_the_header() {
    let runtime = runtime(Ledger::<true>::new(true));
    let page = runtime
        .test("/admin/ledger", Viewer::authenticated("alice"))
        .await
        .expect("mount");
    let (header, toolbar) = split(page.html());
    for method in [
        "$resource.action.export\"",
        "$resource.action.export-xlsx\"",
    ] {
        assert!(toolbar.contains(method), "{method} not in {toolbar}");
        assert!(!header.contains(method), "{method} in {header}");
    }
    assert!(toolbar.contains("kxed-button-default"), "{toolbar}");
    let export = &toolbar[..toolbar.find(">Export").expect("export label")];
    let tag = &export[export.rfind("<button").expect("button")..];
    assert!(
        !tag.contains("data-kxed-size"),
        "follows toolbar_size: {tag}"
    );
    assert!(header.contains("$resource.action.sync"), "{header}");
    assert!(!toolbar.contains("$resource.action.sync"), "{toolbar}");
}

#[tokio::test]
async fn exports_without_in_toolbar_stay_in_the_header() {
    let runtime = runtime(Ledger::<false>::new(true));
    let page = runtime
        .test("/admin/ledger", Viewer::authenticated("alice"))
        .await
        .expect("mount");
    let html = page.html();
    let toolbar = html.find("kxed-table-toolbar\"").expect("toolbar");
    let (header, table) = html.split_at(toolbar);
    assert!(header.contains("$resource.action.export\""), "{header}");
    assert!(!table.contains("$resource.action.export"), "{table}");
}

#[tokio::test]
async fn toolbar_exports_are_hidden_without_the_export_grant() {
    let runtime = runtime(Ledger::<true>::new(false));
    let page = runtime
        .test("/admin/ledger", Viewer::authenticated("alice"))
        .await
        .expect("mount");
    assert!(
        !page.html().contains("$resource.action.export"),
        "{}",
        page.html()
    );
}

#[tokio::test]
async fn a_toolbar_export_redirects_with_the_current_filters_sort_and_format() {
    let runtime = runtime(Ledger::<true>::new(true));
    let mut page = runtime
        .test(
            "/admin/ledger?ledger_s_title=Note&ledger_search=Note&ledger_sort=title&ledger_dir=desc",
            Viewer::authenticated("alice"),
        )
        .await
        .expect("mount");
    for (method, format) in [
        ("$resource.action.export", None),
        ("$resource.action.export-xlsx", Some("&format=xlsx")),
    ] {
        page.call(method, []).await.expect("export call");
        let url = page
            .effects()
            .iter()
            .find_map(|effect| match effect {
                Effect::Redirect { url } => Some(url.clone()),
                _ => None,
            })
            .unwrap_or_else(|| panic!("no redirect: {:?}", page.effects()));
        assert!(url.starts_with("/admin/ledger/export?"), "{url}");
        for part in [
            "ledger_s_title=Note",
            "ledger_search=Note",
            "ledger_sort=title",
            "ledger_dir=desc",
        ] {
            assert!(url.contains(part), "{part} missing in {url}");
        }
        assert_eq!(url.contains("format="), format.is_some(), "{url}");
        if let Some(format) = format {
            assert!(url.ends_with(format), "{url}");
        }
    }
}

#[test]
#[should_panic(expected = "in_toolbar() only applies to ActionScope::Page")]
fn in_toolbar_on_a_record_action_fails_loud() {
    let _ = ResourceAction::new("archive", ActionScope::Record).in_toolbar();
}
