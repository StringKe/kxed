//! 表单顶层 `Tabs` 的纸面外观与嵌套降级回归测试：
//! 验证顶层 `Tabs` 表单由 `Tabs` 自己承载单层卡片外框、`Tab` 内部 `Section` / `Fieldset` / `LocalizedTabs`
//! 及详情页 `Section > Tabs > Infolist` 均保持 `data-kxed-surface="auto"` 自动降级，且纯裸字段表单依然保留纸面外框。

use crate::fly::panel::{Panel, PanelAccess};
use crate::fly::resource::{ResourceAccess, ResourceContract, ResourceError, ResourceRoutes};
use crate::fly::{ADMIN_STYLE, DocumentLayout, PanelShellLayout};
use crate::sdui::infolist::{Infolist, TextEntry};
use crate::sdui::layouts::{Fieldset, LocalizedTabs, Section, Tab, Tabs};
use crate::sdui::table::{MemoryRecords, SharedRecordSource, Table, TableState};
use crate::sdui::{
    Assets, LivecellRuntime, PageLanguage, Schema, TextColumn, TextInput, Toggle, Viewer,
};
use serde_json::{Value, json};
use std::sync::Arc;

struct AllowAll;

impl PanelAccess for AllowAll {
    async fn allows(&self, _: &str, _: &Viewer, _: &str) -> Result<bool, String> {
        Ok(true)
    }
}

#[derive(Clone, Default)]
struct TopTabsResource;

impl ResourceContract for TopTabsResource {
    type Record = Value;
    type Id = u64;

    fn routes() -> ResourceRoutes {
        ResourceRoutes::new("/top-tabs")
    }

    fn label() -> String {
        "站点配置".to_owned()
    }

    fn record_label(record: &Value, _: &impl PageLanguage) -> String {
        record["name"].as_str().unwrap_or("站点").to_owned()
    }

    fn table(state: &TableState) -> Table {
        Table::make(state).column(TextColumn::make("name").label("名称"))
    }

    fn form() -> Schema {
        Schema::new().component(
            Tabs::make("site_tabs").tabs([
                Tab::make("基本设置").schema(
                    Schema::new()
                        .component(
                            Section::make("基础信息").schema(
                                Schema::new()
                                    .component(TextInput::make("site_name").label("站点名称"))
                                    .component(TextInput::make("domain").label("访问域名")),
                            ),
                        )
                        .component(
                            Fieldset::make("灰度开关").schema(
                                Schema::new()
                                    .component(Toggle::make("beta_ui").label("启用新版后台界面")),
                            ),
                        ),
                ),
                Tab::make("多语言文案").schema(Schema::new().component(LocalizedTabs::field(
                    "welcome_title",
                    [("zh-CN", "简体中文"), ("en", "English")],
                    |path, locale| TextInput::make(path).label(format!("欢迎标题（{locale}）")),
                ))),
            ]),
        )
    }

    fn infolist(record: &Value) -> Infolist {
        Infolist::make(record.clone()).entry(TextEntry::make("name").label("名称"))
    }

    fn detail(record: &Value) -> Schema {
        Schema::new().component(Section::make("运行概览").schema(Schema::new().component(
            Tabs::make("detail_tabs").tabs([Tab::make("基础字段").schema(
                Schema::new().component(
                    Infolist::make(record.clone()).entry(TextEntry::make("name").label("名称")),
                ),
            )]),
        )))
    }

    fn record_value(record: &Value) -> Value {
        record.clone()
    }

    async fn access(&self, _: &Viewer, _: Option<&u64>) -> Result<ResourceAccess, ResourceError> {
        Ok(ResourceAccess::all())
    }

    fn records(&self, _: &Viewer) -> SharedRecordSource {
        SharedRecordSource::new(MemoryRecords::new(vec![json!({"id": 1, "name": "主站"})]))
    }

    async fn find(&self, _: &Viewer, _: &u64) -> Result<Value, ResourceError> {
        Ok(json!({"id": 1, "name": "主站"}))
    }

    async fn create(&self, _: &Viewer, _: &Value) -> Result<u64, ResourceError> {
        Ok(1)
    }
}

#[derive(Clone, Default)]
struct BareFieldsResource;

impl ResourceContract for BareFieldsResource {
    type Record = Value;
    type Id = u64;

    fn routes() -> ResourceRoutes {
        ResourceRoutes::new("/bare-fields")
    }

    fn label() -> String {
        "快捷参数".to_owned()
    }

    fn record_label(record: &Value, _: &impl PageLanguage) -> String {
        record["key"].as_str().unwrap_or("参数").to_owned()
    }

    fn table(state: &TableState) -> Table {
        Table::make(state).column(TextColumn::make("key").label("键"))
    }

    fn form() -> Schema {
        Schema::new()
            .component(TextInput::make("key").label("参数键"))
            .component(Toggle::make("enabled").label("立即生效"))
    }

    fn infolist(record: &Value) -> Infolist {
        Infolist::make(record.clone()).entry(TextEntry::make("key").label("键"))
    }

    fn record_value(record: &Value) -> Value {
        record.clone()
    }

    async fn access(&self, _: &Viewer, _: Option<&u64>) -> Result<ResourceAccess, ResourceError> {
        Ok(ResourceAccess::all())
    }

    fn records(&self, _: &Viewer) -> SharedRecordSource {
        SharedRecordSource::new(MemoryRecords::new(vec![]))
    }

    async fn find(&self, _: &Viewer, _: &u64) -> Result<Value, ResourceError> {
        Ok(json!({"id": 1, "key": "k"}))
    }

    async fn create(&self, _: &Viewer, _: &Value) -> Result<u64, ResourceError> {
        Ok(1)
    }
}

async fn render_panel_page(path: &str) -> String {
    let runtime = LivecellRuntime::default();
    Panel::new("admin", "/admin", Arc::new(AllowAll))
        .layout(PanelShellLayout::side())
        .resource(TopTabsResource)
        .resource(BareFieldsResource)
        .register(&runtime)
        .expect("register panel");
    let mounted = runtime
        .mount(path, None, Viewer::authenticated("tester"))
        .await
        .expect("mount page");
    DocumentLayout::new()
        .document(mounted.chrome.title_or(path), &mounted)
        .to_html()
        .expect("render html")
}

#[test]
fn admin_css_excludes_top_level_tabs_from_bare_form_card_rules() {
    let assets = Assets::default().styles([ADMIN_STYLE]);
    let css = assets.file("admin.css").expect("admin stylesheet");
    let expected = ".kxed-fly :is(.kxed-resource-page-body, .kxed-resource-page-main) > .kxed-resource-form:not(:has(> :is(.kxed-section, .kxed-fieldset, .kxed-wizard, .kxed-tabs, .kxed-card, .kxed-collapse)))";
    assert_eq!(
        css.matches(expected).count(),
        3,
        "宽屏纸面、纸面内底栏分隔线与窄屏内边距三处裸字段规则都必须排除顶层 .kxed-tabs"
    );
    assert!(
        !css.contains(":is(.kxed-section, .kxed-fieldset, .kxed-wizard))"),
        "不应残留漏排除 .kxed-tabs 的旧选择器"
    );
    assert!(
        css.contains(".kxed-tabs, .kxed-tab-panel"),
        "顶层 Tabs 及其面板需在窄屏下保持 min-width: 0"
    );
}

#[test]
fn resource_css_aligns_top_level_tabs_spacing_and_mixed_form_padding() {
    let css = include_str!("../../../../assets/resource.css");
    assert!(
        css.contains(
            ".kxed-resource-form > :is(.kxed-section, .kxed-fieldset, .kxed-tabs) + :is(.kxed-section, .kxed-fieldset, .kxed-tabs)"
        ),
        "相邻顶层区块间距应覆盖 .kxed-tabs"
    );
    assert!(
        css.contains(
            ".kxed-resource-form > :is(.kxed-section, .kxed-fieldset, :is(.kxed-collapse, .kxed-card, .kxed-infolist):is([data-kxed-surface=\"auto\"], [data-kxed-surface=\"card\"], [data-kxed-surface=\"filled\"]), .kxed-wizard, .kxed-tabs, .kxed-tab-group-filter, .kxed-alert)"
        ),
        "混合表单缩进后，.kxed-tabs 与按组筛选的那一排等容器必须用等量负外边距退回原宽"
    );
    assert!(
        css.contains(
            ".kxed-resource-form:not(:has(> :is(.kxed-wizard, .kxed-section, .kxed-fieldset))):has(> .kxed-tabs:is([data-kxed-surface=\"auto\"], [data-kxed-surface=\"card\"]))"
        ),
        "纯 Tabs 混合表单的裸字段应按 Tabs 内边距对齐"
    );
}

#[tokio::test]
async fn top_level_tabs_and_bare_fields_forms_render_expected_surface_structure() {
    let tabs_html = render_panel_page("/admin/top-tabs/create").await;
    assert!(
        tabs_html.contains("class=\"kxed-resource-form\""),
        "{tabs_html}"
    );
    assert!(
        tabs_html.contains("class=\"kxed-tabs\" data-kxed-surface=\"auto\""),
        "{tabs_html}"
    );
    assert!(
        tabs_html.contains("class=\"kxed-section\" data-kxed-surface=\"auto\""),
        "{tabs_html}"
    );
    assert!(
        tabs_html.contains("class=\"kxed-fieldset\" data-kxed-surface=\"auto\""),
        "{tabs_html}"
    );
    assert!(
        tabs_html.contains("welcome_title_locales-tab-0"),
        "Tab 内 LocalizedTabs 应正常渲染: {tabs_html}"
    );
    assert_eq!(
        tabs_html
            .matches("class=\"kxed-tabs\" data-kxed-surface=\"auto\"")
            .count(),
        1,
        "顶层 Tabs 应声明 data-kxed-surface=\"auto\""
    );
    assert_eq!(
        tabs_html
            .matches("class=\"kxed-tabs kxed-tabs-compact\" data-kxed-surface=\"plain\"")
            .count(),
        1,
        "嵌套 LocalizedTabs::field 应默认声明紧凑态与 data-kxed-surface=\"plain\""
    );

    let bare_html = render_panel_page("/admin/bare-fields/create").await;
    assert!(
        bare_html.contains("class=\"kxed-resource-form\""),
        "{bare_html}"
    );
    assert!(
        !bare_html.contains("class=\"kxed-tabs\"")
            && !bare_html.contains("class=\"kxed-section\"")
            && !bare_html.contains("class=\"kxed-fieldset\"")
            && !bare_html.contains("class=\"kxed-wizard\""),
        "纯裸字段表单不含容器类，因此保留 admin.css 纸面外框: {bare_html}"
    );
}

#[tokio::test]
async fn detail_section_nested_tabs_and_infolist_stay_auto_for_single_surface_degradation() {
    let detail_html = render_panel_page("/admin/top-tabs/1").await;
    let section_pos = detail_html
        .find("class=\"kxed-section\" data-kxed-surface=\"auto\"")
        .expect("详情页外层 Section 应写出 data-kxed-surface=\"auto\"");
    let tabs_pos = detail_html
        .find("class=\"kxed-tabs\" data-kxed-surface=\"auto\"")
        .expect("Section 内嵌 Tabs 应写出 data-kxed-surface=\"auto\"");
    let infolist_pos = detail_html
        .find("class=\"kxed-infolist\" data-kxed-surface=\"auto\"")
        .expect("Tab 内嵌 Infolist 应写出 data-kxed-surface=\"auto\"");
    assert!(
        section_pos < tabs_pos && tabs_pos < infolist_pos,
        "应按 Section[auto] > Tabs[auto] > Infolist[auto] 嵌套"
    );

    let surface_css = include_str!("../../../../assets/surface.css");
    assert!(
        surface_css.contains(
            "[data-kxed-surface=\"auto\"]:not(:is([data-kxed-surface=\"card\"], [data-kxed-surface=\"filled\"], [data-kxed-surface=\"separated\"], [data-kxed-surface=\"auto\"], .kxed-builder-block, .kxed-repeater-item, .kxed-modal-body, .kxed-drawer-body, .kxed-resource-form:has(> .kxed-wizard)) *)"
        ),
        "surface.css 必须仅给最外层 auto 容器绘制边框与底色"
    );
    let enhancements_css = include_str!("../../../../assets/fly-enhancements.css");
    assert!(
        enhancements_css.contains(
            ":not([data-kxed-surface-force=\"card\"], [data-kxed-surface=\"plain\"], [data-kxed-surface=\"auto\"])"
        ),
        "fly-enhancements.css 必须跳过 data-kxed-surface=\"auto\"，不破坏三层嵌套自动降级"
    );
}

#[test]
fn grid_wrapped_section_form_excludes_outer_bare_form_card_border() {
    let assets = Assets::default().styles([ADMIN_STYLE]);
    let admin_css = assets.file("admin.css").expect("admin stylesheet");
    let transparent_exclusion = ":not(:has(> :is(.kxed-grid, .kxed-group, .kxed-stack, .kxed-split, .kxed-infolist-split) :is(.kxed-section, .kxed-fieldset, .kxed-wizard, .kxed-tabs, .kxed-card, .kxed-collapse)))";
    assert_eq!(
        admin_css.matches(transparent_exclusion).count(),
        3,
        "宽屏纸面、纸面内底栏分隔线与窄屏内边距三处规则都必须穿透透明布局容器，避免 Grid -> Section 产生双层外框"
    );

    let resource_css = include_str!("../../../../assets/resource.css");
    assert!(
        resource_css.contains(
            ".kxed-resource-form > :is(.kxed-grid, .kxed-group, .kxed-stack, .kxed-split, .kxed-infolist-split):has(:is(.kxed-section, .kxed-fieldset, :is(.kxed-collapse, .kxed-card, .kxed-infolist):is([data-kxed-surface=\"auto\"], [data-kxed-surface=\"card\"], [data-kxed-surface=\"filled\"]), .kxed-wizard, .kxed-tabs))"
        ),
        "含分组容器的透明布局容器应与分组容器一样退回原宽，不被混合表单缩进"
    );
}
