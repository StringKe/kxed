//! 各种形状的表单页连同进入它的链接上的占位声明，固定成 `web/tests/fixtures/form-pages.json`。
//! 浏览器用例 `mixed-form-alignment.browser.test.ts` 拿它对照占位与实页的首字段位置，所以这份文件必须是服务端当前的输出。
//! 表单页结构有意改变时，带 `KXED_TEST_FORM_PAGES_BLESS=1` 跑本用例重新生成，再跑浏览器用例。

use crate::fly::panel::{Panel, PanelAccess};
use crate::fly::resource::{
    ActionScope, ResourceAccess, ResourceAction, ResourceContract, ResourceError, ResourceRoutes,
};
use crate::fly::{DocumentLayout, PanelShellLayout};
use crate::sdui::infolist::{Infolist, TextEntry};
use crate::sdui::table::{MemoryRecords, SharedRecordSource, Table, TableState};
use crate::sdui::{
    Collapse, CollapsePanel, Fieldset, Grid, LivecellRuntime, PageLanguage, Repeater, RepeaterItem,
    Schema, Section, Step, Surface, Tab, Tabs, TextColumn, TextInput, Viewer, Wizard,
};
use serde_json::{Value, json};
use std::sync::Arc;

type Form = fn() -> Schema;

const SHAPES: [(&str, Form); 18] = [
    ("/bare", || pair("")),
    ("/grid", || Schema::new().component(grid())),
    ("/grid-groups", || {
        let group = Fieldset::make("Switches").schema(pair("g"));
        Schema::new().component(grid().child(group))
    }),
    ("/section", || section(|section| section)),
    ("/fields-then-section", || {
        pair("").component(Section::make("Details").schema(pair("s")))
    }),
    ("/section-plain", || {
        section(|section| section.surface(Surface::Plain))
    }),
    ("/section-filled", || {
        section(|section| section.without_heading().surface(Surface::Filled))
    }),
    ("/section-compact", || section(Section::compact)),
    ("/tabs", || {
        let tabs = ["Basic", "Limits"].map(|name| Tab::make(name).schema(pair(name)));
        Schema::new().component(Tabs::make("tabs").tabs(tabs))
    }),
    ("/collapse", || {
        Schema::new().component(collapse(pair("a")).open(vec!["a".to_owned()]))
    }),
    ("/wizard", || {
        let steps = ["One", "Two"].map(|name| Step::make(name).schema(pair(name)));
        Schema::new().component(Wizard::make("steps").steps(steps))
    }),
    ("/fieldset", || {
        Schema::new().component(Fieldset::make("Details").schema(pair("")))
    }),
    ("/fieldset-compact", || {
        Schema::new().component(Fieldset::make("Details").compact().schema(pair("")))
    }),
    ("/grid-repeater-group", || {
        Schema::new().component(grid().child(lines(section(|section| section))))
    }),
    ("/grid-folded-group", || {
        Schema::new().component(grid().child(collapse(section(|section| section))))
    }),
    ("/grid-repeater-panels-then-section", || {
        Schema::new()
            .component(grid().child(lines(Schema::new().component(collapse(pair("a"))))))
            .component(Section::make("Details").schema(pair("s")))
    }),
    ("/collapse-plain", || {
        let panel = collapse(pair("a")).surface(Surface::Plain);
        Schema::new().component(panel.open(vec!["a".to_owned()]))
    }),
    ("/sections", || {
        ["Details", "More"].iter().fold(Schema::new(), |all, name| {
            all.component(Section::make(*name).schema(pair(name)))
        })
    }),
];

/// 带框的面板；缺省外观另有 `/collapse-plain`。
fn collapse(schema: Schema) -> Collapse {
    Collapse::make("more")
        .surface(Surface::Auto)
        .panel(CollapsePanel::make("a", "A").schema(schema))
}

fn lines(schema: Schema) -> Repeater {
    Repeater::make("lines").items([RepeaterItem::make("one").schema(schema)])
}

fn pair(prefix: &str) -> Schema {
    ["first", "second"]
        .iter()
        .fold(Schema::new(), |schema, name| {
            schema.component(TextInput::make(format!("{prefix}{name}")).label(*name))
        })
}

fn grid() -> Grid {
    Grid::make(1u8).columns_md(2u8).schema(pair(""))
}

fn section(look: fn(Section) -> Section) -> Schema {
    Schema::new().component(look(Section::make("Details")).schema(pair("")))
}

struct AllowAll;

impl PanelAccess for AllowAll {
    async fn allows(&self, _: &str, _: &Viewer, _: &str) -> Result<bool, String> {
        Ok(true)
    }
}

#[derive(Clone)]
struct Shaped<const N: usize>;

impl<const N: usize> ResourceContract for Shaped<N> {
    type Record = Value;
    type Id = u64;

    fn routes() -> ResourceRoutes {
        ResourceRoutes::new(SHAPES[N].0)
    }

    fn label() -> String {
        "item".to_owned()
    }

    fn record_label(_: &Value, _: &impl PageLanguage) -> String {
        "item".to_owned()
    }

    fn table(state: &TableState) -> Table {
        Table::make(state).column(TextColumn::make("first"))
    }

    fn form() -> Schema {
        SHAPES[N].1()
    }

    fn infolist(record: &Value) -> Infolist {
        Infolist::make(record.clone()).entry(TextEntry::make("first"))
    }

    fn record_value(record: &Value) -> Value {
        record.clone()
    }

    async fn access(&self, _: &Viewer, _: Option<&u64>) -> Result<ResourceAccess, ResourceError> {
        Ok(ResourceAccess::all())
    }

    fn actions(&self) -> Vec<ResourceAction> {
        vec![ResourceAction::new("Disable", ActionScope::Record)]
    }

    async fn authorize_action(
        &self,
        _: &Viewer,
        _: &str,
        _: Option<&u64>,
    ) -> Result<bool, ResourceError> {
        Ok(true)
    }

    fn records(&self, _: &Viewer) -> SharedRecordSource {
        SharedRecordSource::new(MemoryRecords::new(vec![]))
    }

    async fn find(&self, _: &Viewer, _: &u64) -> Result<Value, ResourceError> {
        Ok(json!({ "id": 1 }))
    }

    async fn create(&self, _: &Viewer, _: &Value) -> Result<u64, ResourceError> {
        Ok(1)
    }
}

async fn main_of(runtime: &LivecellRuntime, path: &str) -> String {
    let mounted = runtime
        .mount(path, None, Viewer::authenticated("tester"))
        .await
        .expect("mount page");
    let html = DocumentLayout::new()
        .document("form", &mounted)
        .to_html()
        .expect("render html");
    let start = html.find("<main").expect("content area");
    let end = html.find("</main>").expect("content area ends");
    crate::fly::strip_kx_anchors(&html[start..end + "</main>".len()])
}

#[tokio::test]
async fn the_browser_fixture_is_what_every_form_shape_renders() {
    let runtime = LivecellRuntime::default();
    Panel::new("admin", "/admin", Arc::new(AllowAll))
        .layout(PanelShellLayout::side())
        .resource(Shaped::<0>)
        .resource(Shaped::<1>)
        .resource(Shaped::<2>)
        .resource(Shaped::<3>)
        .resource(Shaped::<4>)
        .resource(Shaped::<5>)
        .resource(Shaped::<6>)
        .resource(Shaped::<7>)
        .resource(Shaped::<8>)
        .resource(Shaped::<9>)
        .resource(Shaped::<10>)
        .resource(Shaped::<11>)
        .resource(Shaped::<12>)
        .resource(Shaped::<13>)
        .resource(Shaped::<14>)
        .resource(Shaped::<15>)
        .resource(Shaped::<16>)
        .resource(Shaped::<17>)
        .register(&runtime)
        .expect("register panel");

    let mut visits = SHAPES
        .map(|(route, _)| (format!("/admin{route}"), format!("/admin{route}/create")))
        .to_vec();
    // 编辑页的页头带按钮，窄屏会折成两行；详情页上有进入它的链接。
    visits.push((
        "/admin/section/1".to_owned(),
        "/admin/section/1/edit".to_owned(),
    ));
    let mut pages = Vec::new();
    for (from, to) in visits {
        let source = main_of(&runtime, &from).await;
        let link = source
            .split("<a ")
            .find(|link| link.contains(&format!("href=\"{to}")))
            .expect("link to the form");
        let shape = link.split("data-kxed-skeleton=\"").nth(1).expect("shape");
        pages.push(json!({
            "path": to,
            "skeleton": shape.split('"').next(),
            "main": main_of(&runtime, &to).await,
        }));
    }
    let actual = serde_json::to_string_pretty(&pages).expect("encode") + "\n";

    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/web/tests/fixtures/form-pages.json"
    );
    if std::env::var_os("KXED_TEST_FORM_PAGES_BLESS").is_some() {
        std::fs::write(path, &actual).expect("write fixture");
    }
    let committed = std::fs::read_to_string(path).unwrap_or_default();
    assert!(
        committed == actual,
        "form page markup changed; rerun with KXED_TEST_FORM_PAGES_BLESS=1, then run mixed-form-alignment.browser.test.ts"
    );
}
