//! 脱离 `ResourceContract` 的嵌入式数据表积木：封装 `TableState`、`PanelDefaults` 继承、
//! location/query 同步、异步筛选选项加载、事件分派与空态/错误渲染。

mod actions;

use crate::fly::ResourceError;
use crate::fly::i18n::msg;
use crate::fly::panel::PanelDefaults;
use crate::fly::resource::actions::ActionState;
use crate::fly::resource::feedback::notify_error;
use crate::sdui::table::{
    FilterTabs, MAX_PER_PAGE, PaginationMode, SharedRecordSource, SortDirection, Table, TableEvent,
    TableQuery, TableSort, TableState,
};
use crate::sdui::{
    Closure, ComponentEvent, EventCtx, Language, Link, MountCtx, RenderCtx, SchemaRender, Text,
};
use kxed_view::RenderSsr;
use serde_json::{Map, Value};
use std::sync::Arc;

type TableBuilder = Arc<dyn Fn(&TableState) -> Table + Send + Sync>;

/// 独立嵌入式表格积木：无需伪造 `ResourceContract` 即可在任意自定义页面挂载分页/筛选/预览表。
pub struct FlyTable {
    name: String,
    build: TableBuilder,
    base_defaults: TableQuery,
    table: TableState,
    pagination_mode: PaginationMode,
    tabs: FilterTabs,
    empty_heading: Option<Text>,
    empty_description: Option<Text>,
    sync_url: bool,
    paginated: bool,
    language: Language,
    filter_options: Map<String, Value>,
    actions: Option<ActionState>,
    key_field: &'static str,
}

impl FlyTable {
    /// 用表名、数据源与声明式 `Table` 构造器创建独立表格积木；表名自动隔离 URL 前缀与 `$table.<name>` 状态空间。
    pub fn new(
        name: impl Into<String>,
        source: impl Into<SharedRecordSource>,
        build: impl Fn(&TableState) -> Table + Send + Sync + 'static,
    ) -> Self {
        let name = name.into();
        let build: TableBuilder = Arc::new(build);
        let base_defaults = TableQuery::new();
        let mut table = TableState::new(name.clone(), source).with_defaults(base_defaults.clone());
        let capabilities = build(&table).capabilities();
        let effective = PanelDefaults::current()
            .apply_to_table_query_for_capabilities(base_defaults.clone(), &capabilities);
        table.set_defaults(effective);
        let table = table.declare(capabilities);
        Self {
            name,
            build,
            base_defaults,
            table,
            pagination_mode: PaginationMode::default(),
            tabs: FilterTabs::new(),
            empty_heading: None,
            empty_description: None,
            sync_url: true,
            paginated: true,
            language: Language::default(),
            filter_options: Map::new(),
            actions: None,
            key_field: "id",
        }
    }

    #[must_use]
    pub fn defaults(mut self, defaults: TableQuery) -> Self {
        self.base_defaults = defaults;
        self.sync_panel_defaults();
        self
    }

    #[must_use]
    pub fn default_sort(mut self, column: impl Into<String>, direction: SortDirection) -> Self {
        let column = column.into();
        let trimmed = column.trim();
        if !trimmed.is_empty() {
            self.base_defaults
                .set_sort(Some(TableSort::new(trimmed, direction)));
            self.sync_panel_defaults();
        }
        self
    }

    #[must_use]
    pub fn default_sort_asc(self, column: impl Into<String>) -> Self {
        self.default_sort(column, SortDirection::Ascending)
    }

    #[must_use]
    pub fn default_sort_desc(self, column: impl Into<String>) -> Self {
        self.default_sort(column, SortDirection::Descending)
    }

    #[must_use]
    pub fn without_default_sort(mut self) -> Self {
        self.base_defaults = self.base_defaults.without_default_sort();
        self.sync_panel_defaults();
        self
    }

    #[must_use]
    pub fn pagination_mode(mut self, mode: PaginationMode) -> Self {
        self.pagination_mode = mode;
        self.base_defaults = self.base_defaults.clone().with_pagination_mode(mode);
        self.sync_panel_defaults();
        self
    }

    /// 几行的小表用：一次取回全部行，不渲染分页条与每页条数选择器。
    // shortcut: 取数接口一次最多 `MAX_PER_PAGE` 条，超出时保留上一页、下一页，免得其余行无处可看；要真正不限条数得先给 `TableQuery` 加不分页的查询。
    #[must_use]
    pub fn without_pagination(mut self) -> Self {
        self.paginated = false;
        self.sync_panel_defaults();
        self
    }

    #[must_use]
    pub fn empty_heading(mut self, heading: impl Into<Text>) -> Self {
        self.empty_heading = Some(heading.into());
        self
    }

    #[must_use]
    pub fn empty_description(mut self, description: impl Into<Text>) -> Self {
        self.empty_description = Some(description.into());
        self
    }

    #[must_use]
    pub fn filter_tabs(mut self, tabs: FilterTabs) -> Self {
        self.set_filter_tabs(tabs);
        self
    }

    /// 关闭事件后的 `sync_url` 地址栏回写，适合不希望污染主 URL 的轻量预览表。
    #[must_use]
    pub fn without_url_sync(mut self) -> Self {
        self.sync_url = false;
        self
    }

    pub fn set_filter_tabs(&mut self, tabs: FilterTabs) {
        self.tabs = tabs;
        self.table.declare_tabs(&self.tabs);
    }

    /// 切换数据源（例如按当前维度 Tab 换源），同时清除旧快照与过期选中。
    pub fn set_source(&mut self, source: impl Into<SharedRecordSource>) {
        self.table.set_source(source);
    }

    /// 装载表格：继承 `PanelDefaults`、同步当前路径/query、并发拉取首屏记录与异步筛选选项。
    pub async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> Result<(), ResourceError> {
        self.sync_panel_defaults();
        self.language = ctx.language();
        let viewer = ctx.viewer().clone();
        self.table
            .set_viewer_scope(crate::sdui::table::url::viewer_scope(&viewer));
        self.table.read_location(ctx.path(), ctx.query());
        let table_def = (self.build)(&self.table);
        let query = self.table.source_query();
        let language = &self.language;
        let ((), options) = tokio::join!(
            self.table.load(),
            table_def.load_async_filter_options(&viewer, &query, language, false),
        );
        self.filter_options = options?;
        let runner = ctx.procedures().ok().map(|p| p.runner());
        self.refresh_actions(&viewer, runner).await?;
        Ok(())
    }

    /// 事件期重新拉取当前查询的数据与筛选选项，页码越界回退时按需同步地址栏。
    pub async fn reload(&mut self, ctx: &mut EventCtx<'_>) -> Result<(), ResourceError> {
        self.table
            .set_viewer_scope(crate::sdui::table::url::viewer_scope(ctx.viewer()));
        self.table.load().await;
        if self.sync_url && !self.table.matches_location() {
            self.table.sync_url(ctx);
        }
        let table_def = (self.build)(&self.table);
        let query = self.table.source_query();
        let updated = table_def
            .load_async_filter_options(ctx.viewer(), &query, &self.language, true)
            .await?;
        self.filter_options.extend(updated);
        let runner = ctx.procedures().ok().map(|p| p.runner());
        self.refresh_actions(ctx.viewer(), runner).await?;
        Ok(())
    }

    /// 切换数据源并立即重载（适合切 Tab 或页头刷新动作后同步刷新附属预览表）。
    pub async fn reload_with_source(
        &mut self,
        source: impl Into<SharedRecordSource>,
        ctx: &mut EventCtx<'_>,
    ) -> Result<(), ResourceError> {
        self.set_source(source);
        self.reload(ctx).await
    }

    /// 切换数据源并重载数据与筛选/动作状态，但不覆写地址栏 URL（供 `PageWorkbench` 切 Tab 刷新使用，避免覆盖 `PageTabs` 的新导航地址）。
    pub(crate) async fn reload_source_keeping_url(
        &mut self,
        source: impl Into<SharedRecordSource>,
        ctx: &mut EventCtx<'_>,
    ) -> Result<(), ResourceError> {
        let prev = self.sync_url;
        self.sync_url = false;
        let res = self.reload_with_source(source, ctx).await;
        self.sync_url = prev;
        res
    }

    /// 处理属于本表的翻页、排序、筛选、密度、列显隐等事件；非本表事件返回 `TableEvent::Ignored`。
    pub async fn handle_event(
        &mut self,
        event: &ComponentEvent,
        ctx: &mut EventCtx<'_>,
    ) -> TableEvent {
        if let Some(action_event) = self.dispatch_action_event(event, ctx).await {
            return action_event;
        }
        self.table
            .set_viewer_scope(crate::sdui::table::url::viewer_scope(ctx.viewer()));
        let outcome = self.table.handle(event, ctx).await;
        match outcome {
            TableEvent::Reload => {
                if self.sync_url {
                    self.table.sync_url(ctx);
                }
                let table_def = (self.build)(&self.table);
                let query = self.table.source_query();
                match table_def
                    .load_async_filter_options(ctx.viewer(), &query, &self.language, true)
                    .await
                {
                    Ok(updated) => self.filter_options.extend(updated),
                    Err(error) => notify_error(ctx, &error),
                }
                let runner = ctx.procedures().ok().map(|p| p.runner());
                if let Err(error) = self.refresh_actions(ctx.viewer(), runner).await {
                    notify_error(ctx, &error);
                }
            }
            TableEvent::Unchanged if self.sync_url && !self.table.matches_location() => {
                self.table.sync_url(ctx);
            }
            TableEvent::Unchanged | TableEvent::Ignored => {}
        }
        outcome
    }

    /// 构造配置好的 `Table` 组件（含窄屏堆叠、`PanelDefaults` 筛选布局与空态文案），可直接拼入任意 `Schema`。
    pub fn table(&self) -> Table {
        let mut table = (self.build)(&self.table)
            .stacked_on_narrow()
            .pagination_mode(self.pagination_mode)
            .filters_layout_or(PanelDefaults::current().current_filters_layout());
        table = if self.paginated {
            table.per_page_options_or([10, 25, 50, 100])
        } else {
            table.per_page_options([])
        };
        if !self.tabs.is_empty() {
            table = table.filter_tabs(self.tabs.clone());
        }
        // 分页表列多，用户要靠列设置收起；判定还要看筛选标签，所以放在它之后。
        if !self.paginated {
            table = table.column_settings_only_when_useful();
        }
        if self.table.has_active_filters() {
            table = table
                .empty_heading(msg("fly-list-no-match"))
                .empty_description(msg("fly-list-no-match-description"))
                .empty_actions([Link::make(
                    msg("fly-clear-filters"),
                    self.table.clear_all_filters_url(),
                )
                .variant_default()]);
        } else {
            let heading = self
                .empty_heading
                .as_ref()
                .map(|text| Closure::value(crate::fly::i18n::label(&self.language, text)))
                .unwrap_or_else(|| msg("fly-list-empty-title"));
            let description = self
                .empty_description
                .as_ref()
                .map(|text| Closure::value(crate::fly::i18n::label(&self.language, text)))
                .unwrap_or_else(|| msg("fly-list-empty-readonly-description"));
            table = table.empty_heading(heading).empty_description(description);
        }
        self.apply_actions_to_table(table)
    }

    /// 直接渲染为 `RenderSsr`，便于在自定义页面正文与 `FlyForm`、`PageTabs` 自由拼接。
    pub fn render<'a>(&'a self, ctx: RenderCtx<'a>) -> impl RenderSsr + 'a {
        ctx.render(self.table())
    }

    pub fn schema_state(&self) -> Value {
        if self.filter_options.is_empty() {
            return Value::Null;
        }
        serde_json::json!({ "$async_filter_options": self.filter_options })
    }

    pub fn state(&self) -> &TableState {
        &self.table
    }

    pub fn state_mut(&mut self) -> &mut TableState {
        &mut self.table
    }

    pub fn clear(&mut self) {
        self.table
            .set_source(Arc::new(crate::sdui::table::MemoryRecords::new([])));
        self.filter_options.clear();
        if let Some(actions) = self.actions.as_mut() {
            actions.clear();
        }
    }

    fn sync_panel_defaults(&mut self) {
        let mut effective = PanelDefaults::current().apply_to_table_query_for_capabilities(
            self.base_defaults.clone(),
            self.table.capabilities(),
        );
        if !self.paginated {
            effective.set_per_page(MAX_PER_PAGE);
        }
        self.table.set_defaults(effective);
    }
}
