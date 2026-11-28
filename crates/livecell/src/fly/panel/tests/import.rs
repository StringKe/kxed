//! 挂在 Panel 里的导入页与导入结果页带 Panel 外壳：侧栏导航、顶栏与链回所属列表的面包屑；Panel 拒绝时是不带外壳的 403。

use super::Access;
use crate::fly::panel::Panel;
use crate::fly::resource::transfer::{self, TransferRequest, TransferRoute};
use crate::fly::{ImportAction, ResourceAccess, ResourceAction, ResourceContract, ResourceError};
use crate::sdui::{
    cell_text, Language, Layout, LivecellRuntime, MemoryRecords, RecordPage, RecordSource, Schema,
    TableQuery, TextInput, Viewer,
};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

#[derive(Clone, Default)]
struct Rows(Arc<Mutex<Vec<String>>>);

impl ResourceContract for Rows {
    type Record = Value;
    type Id = u64;

    fn label() -> String {
        "Rows".to_owned()
    }

    fn form() -> Schema {
        Schema::new().component(TextInput::make("title"))
    }

    async fn access(&self, _: &Viewer, _: Option<&u64>) -> Result<ResourceAccess, ResourceError> {
        Ok(ResourceAccess::all())
    }

    async fn list(&self, _: &Viewer, query: &TableQuery) -> Result<RecordPage, ResourceError> {
        let rows: Vec<Value> = self
            .0
            .lock()
            .unwrap()
            .iter()
            .enumerate()
            .map(|(id, title)| json!({"id": id + 1, "title": title}))
            .collect();
        Ok(MemoryRecords::new(rows).load(query).await?)
    }

    async fn find(&self, _: &Viewer, _: &u64) -> Result<Value, ResourceError> {
        Err(ResourceError::not_found("Row not found"))
    }

    async fn create(&self, _: &Viewer, data: &Value) -> Result<u64, ResourceError> {
        let mut rows = self.0.lock().unwrap();
        rows.push(cell_text(data.get("title")));
        Ok(rows.len() as u64)
    }

    fn actions() -> Vec<ResourceAction> {
        vec![ImportAction::make()]
    }

    async fn authorize_action(
        &self,
        _: &Viewer,
        _: &str,
        _: Option<&u64>,
    ) -> Result<bool, ResourceError> {
        Ok(true)
    }
}

fn route(rows: &Rows, panel_allows: bool) -> TransferRoute {
    let runtime = LivecellRuntime::default();
    let access = Arc::new(Access(AtomicBool::new(panel_allows)));
    let panel = Panel::new("admin", "/admin", access).resource(rows.clone());
    let (registered, routes) = transfer::collect(|| panel.register(&runtime));
    registered.unwrap();
    routes.into_iter().next().expect("import route")
}

fn request() -> TransferRequest {
    TransferRequest {
        viewer: Viewer::authenticated("alice"),
        params: BTreeMap::new(),
        query: None,
        language: Language::default(),
        csrf: "session-token".to_owned(),
    }
}

fn breadcrumb(html: &str) -> &str {
    let start = html.find("kxed-breadcrumbs").expect("breadcrumb");
    let end = start + html[start..].find("</nav>").expect("breadcrumb end");
    &html[start..end]
}

/// 页面内联的样式表里也有这个 class 名，判据只认侧栏元素本身。
const SIDEBAR: &str = "<aside id=\"kxed-panel-sidebar\"";

fn assert_in_shell(html: &str) {
    assert!(html.contains(SIDEBAR), "{html}");
    assert!(html.contains("class=\"kxed-panel-topbar\""), "{html}");
    let trail = breadcrumb(html);
    assert!(trail.contains("href=\"/admin/rows\""), "{trail}");
}

#[tokio::test]
async fn the_import_page_and_its_result_sit_in_the_panel_shell() {
    let rows = Rows::default();
    let route = route(&rows, true);
    let page = match route.import_page(request()).await {
        Ok(page) => page,
        Err(failure) => panic!(
            "import page failed with {}: {}",
            failure.status, failure.document
        ),
    };
    assert_in_shell(&page);
    assert!(page.contains("kxed-panel-heading"), "{page}");
    assert!(page.contains("value=\"session-token\""), "{page}");
    assert!(page.contains("action=\"/admin/rows/import\""), "{page}");

    let result = match route.import(request(), b"title\nFirst\n".to_vec()).await {
        Ok(result) => result,
        Err(failure) => panic!(
            "import failed with {}: {}",
            failure.status, failure.document
        ),
    };
    assert_in_shell(&result);
    assert_eq!(*rows.0.lock().unwrap(), ["First"]);

    let rejected = route
        .import(request(), b"no-such-column\nx\n".to_vec())
        .await
        .expect_err("a file without known columns is rejected");
    assert_eq!(rejected.status, 422);
    assert_in_shell(&rejected.document);
    assert_in_shell(&route.import_too_large(request()).await.document);
}

/// host 交来的 Layout head：脚本按主题脚本、Morph、runtime、Alpine 的顺序外链到 endpoint 下，基础样式同样经 Layout 外链，组件样式内联。
#[tokio::test]
async fn the_shell_loads_the_layout_scripts_in_order() {
    let head = Layout::new().with_endpoint("/live").head_tags();
    let route = route(&Rows::default(), true).with_head(head);
    let page = match route.import_page(request()).await {
        Ok(page) => page,
        Err(failure) => panic!("import page failed with {}", failure.status),
    };
    let at = |file: &str| {
        let pattern = format!("/{file}\"");
        let index = page
            .find(&pattern)
            .unwrap_or_else(|| panic!("{file}: {page}"));
        assert!(
            page[..index]
                .rfind("<script")
                .is_some_and(|start| page[start..index].contains("src=\"/live/assets/")),
            "{file}: {page}"
        );
        index
    };
    let order = [
        at("theme.js"),
        at("alpine-morph.min.js"),
        at("runtime.js"),
        at("alpine-csp.min.js"),
    ];
    assert!(order.windows(2).all(|pair| pair[0] < pair[1]), "{order:?}");
    let tokens = page
        .find("/tokens.css\" rel=\"stylesheet\"")
        .expect("layout stylesheet");
    let href = page[..tokens].rfind("href=\"/live/assets/");
    assert!(href.is_some_and(|start| tokens - start < 40), "{page}");
    assert!(!page.contains(crate::sdui::STYLE_CSS), "{page}");
    assert!(page.contains("<style"), "{page}");
    assert_in_shell(&route.import_too_large(request()).await.document);
    assert!(route
        .import_too_large(request())
        .await
        .document
        .contains("runtime.js"));
}

#[tokio::test]
async fn a_panel_refusal_is_a_403_without_the_shell() {
    let route = route(&Rows::default(), false);
    let failure = route
        .import_page(request())
        .await
        .expect_err("the panel refuses");
    assert_eq!(failure.status, 403);
    assert!(!failure.document.contains(SIDEBAR), "{}", failure.document);
}
