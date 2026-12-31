//! `TableWidget`：实现 `DashboardWidget` 与 `Widget`，把任意内存数组或聚合查询结果渲染成表格卡片，不绑定 Model。

use super::{DashboardFilters, DashboardLoadCtx, DashboardWidget, TableWidgetColumn, WidgetData};
use crate::fly::ResourceError;
use crate::fly::panel::PanelDefaults;
use crate::sdui::infolist::{row_link, write_cell};
use crate::sdui::schema::{Closure, ClosureCtx, ElementKind, IntoClosure, SchemaComponent};
use crate::sdui::table::TableDensity;
use crate::sdui::{
    AttrBag, AttrBagExt, ComponentFuture, IntoIcon, RenderSink, Viewer, Widget, WidgetChrome,
};
use kxed_view::{Lazy, view};
use serde::Serialize;
use serde_json::Value;
use std::future::Future;
use std::sync::Arc;

type TableLoader = Arc<
    dyn Fn(
            &Viewer,
            &DashboardFilters,
            &DashboardLoadCtx,
        ) -> ComponentFuture<'static, Result<WidgetData<Vec<Value>>, ResourceError>>
        + Send
        + Sync,
>;

/// 渲染态表格卡片，实现 SDUI `Widget`。
pub struct TableCard {
    chrome: WidgetChrome,
    columns: Vec<TableWidgetColumn>,
    rows: Vec<Value>,
    density: TableDensity,
    striped: bool,
    empty_message: String,
    record_url: Option<Closure<String>>,
}

impl Widget for TableCard {
    fn chrome(&self) -> &WidgetChrome {
        &self.chrome
    }

    fn body(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        TableBody {
            columns: &self.columns,
            rows: &self.rows,
            density: self.density,
            striped: self.striped,
            empty_message: &self.empty_message,
            record_url: self.record_url.as_ref(),
        }
        .render(ctx, sink);
    }
}

/// 表格卡片：既可直接作为 `DashboardWidget` 异步取数，也可直接装入 `PageGrid` 渲染内存聚合数组。
pub struct TableWidget {
    chrome: WidgetChrome,
    columns: Vec<TableWidgetColumn>,
    rows: Vec<Value>,
    density: Option<TableDensity>,
    striped: bool,
    empty_message: String,
    loader: Option<TableLoader>,
    record_url: Option<Closure<String>>,
}

const DEFAULT_SPAN: u8 = 12;

impl TableWidget {
    pub fn make(heading: impl Into<String>) -> Self {
        let chrome = WidgetChrome::new()
            .heading(heading.into())
            .column_span(DEFAULT_SPAN);
        Self {
            chrome,
            columns: Vec::new(),
            rows: Vec::new(),
            density: None,
            striped: false,
            empty_message: "No records".to_owned(),
            loader: None,
            record_url: None,
        }
    }
    /// 整行点击跳转到这个地址，与 `Table::record_url` 同一套：求值根是整行记录，链接写在主列（`TableWidgetColumn::record_title`，没有就取首列）。
    pub fn record_url(mut self, url: impl IntoClosure<String>) -> Self {
        self.record_url = Some(url.into_closure());
        self
    }
    pub fn icon(mut self, icon: impl IntoIcon) -> Self {
        self.chrome = self.chrome.icon(icon);
        self
    }
    pub fn description(mut self, description: impl Into<String>) -> Self {
        self.chrome = self.chrome.description(description.into());
        self
    }
    pub fn column_span(mut self, span: u8) -> Self {
        self.chrome = self.chrome.column_span(span);
        self
    }
    pub fn extra(mut self, extra: impl SchemaComponent) -> Self {
        self.chrome = self.chrome.extra(extra);
        self
    }
    pub fn footer(mut self, footer: impl SchemaComponent) -> Self {
        self.chrome = self.chrome.footer(footer);
        self
    }
    /// 外壳不画边框、背景与内边距，标题在表格上方，表格保留自带边框。
    pub fn bare(mut self) -> Self {
        self.chrome = self.chrome.bare();
        self
    }
    pub fn column(self, key: impl Into<String>, label: impl Into<String>) -> Self {
        self.column_with(TableWidgetColumn::make(key, label))
    }
    pub fn column_with(mut self, column: TableWidgetColumn) -> Self {
        self.columns.push(column);
        self
    }
    value_builders! {
        density(density: TableDensity) => density = Some(density);
        striped() => striped = true;
        empty_message(message: impl Into<String>) => empty_message = message.into();
    }

    pub fn rows(mut self, rows: impl IntoIterator<Item = Value>) -> Self {
        self.rows = rows.into_iter().collect();
        self
    }

    pub fn records<T: Serialize>(mut self, records: impl IntoIterator<Item = T>) -> Self {
        self.rows = records
            .into_iter()
            .filter_map(|item| serde_json::to_value(item).ok())
            .collect();
        self
    }

    pub fn load<F, Fut>(mut self, loader: F) -> Self
    where
        F: Fn(Viewer) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<WidgetData<Vec<Value>>, ResourceError>> + Send + 'static,
    {
        self.loader = Some(Arc::new(move |viewer, _, _| {
            Box::pin(loader(viewer.clone()))
        }));
        self
    }

    pub fn load_with_filters<F, Fut>(mut self, loader: F) -> Self
    where
        F: Fn(Viewer, DashboardFilters) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<WidgetData<Vec<Value>>, ResourceError>> + Send + 'static,
    {
        self.loader = Some(Arc::new(move |viewer, filters, _| {
            Box::pin(loader(viewer.clone(), filters.clone()))
        }));
        self
    }

    /// 绑定读取页面级共享 [`DashboardLoadCtx`] 的异步数据源（避免同页多卡片重复查库）。
    pub fn load_with_context<F, Fut>(mut self, loader: F) -> Self
    where
        F: Fn(Viewer, DashboardFilters, DashboardLoadCtx) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<WidgetData<Vec<Value>>, ResourceError>> + Send + 'static,
    {
        self.loader = Some(Arc::new(move |viewer, filters, context| {
            Box::pin(loader(viewer.clone(), filters.clone(), context.clone()))
        }));
        self
    }

    fn effective_density(&self) -> TableDensity {
        self.density.unwrap_or_else(|| {
            PanelDefaults::current()
                .current_table_density()
                .to_table_density()
        })
    }
}

impl Widget for TableWidget {
    fn chrome(&self) -> &WidgetChrome {
        &self.chrome
    }

    fn body(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        TableBody {
            columns: &self.columns,
            rows: &self.rows,
            density: self.effective_density(),
            striped: self.striped,
            empty_message: &self.empty_message,
            record_url: self.record_url.as_ref(),
        }
        .render(ctx, sink);
    }
}

impl DashboardWidget for TableWidget {
    type Data = Vec<Value>;
    type Widget = TableCard;

    async fn load(&self, viewer: &Viewer) -> Result<WidgetData<Self::Data>, ResourceError> {
        self.load_with_filters(viewer, &DashboardFilters::new())
            .await
    }

    async fn load_with_filters(
        &self,
        viewer: &Viewer,
        filters: &DashboardFilters,
    ) -> Result<WidgetData<Self::Data>, ResourceError> {
        self.load_with_context(viewer, filters, &DashboardLoadCtx::empty())
            .await
    }

    async fn load_with_context(
        &self,
        viewer: &Viewer,
        filters: &DashboardFilters,
        context: &DashboardLoadCtx,
    ) -> Result<WidgetData<Self::Data>, ResourceError> {
        if let Some(loader) = &self.loader {
            return loader(viewer, filters, context).await;
        }
        if self.rows.is_empty() {
            Ok(WidgetData::empty())
        } else {
            Ok(WidgetData::new(self.rows.clone()))
        }
    }

    fn build(&self, data: Option<&Self::Data>) -> Self::Widget {
        let rows = data.cloned().unwrap_or_else(|| self.rows.clone());
        TableCard {
            chrome: self.chrome.clone(),
            columns: self.columns.clone(),
            rows,
            density: self.effective_density(),
            striped: self.striped,
            empty_message: self.empty_message.clone(),
            record_url: self.record_url.clone(),
        }
    }
}

struct TableBody<'a> {
    columns: &'a [TableWidgetColumn],
    rows: &'a [Value],
    density: TableDensity,
    striped: bool,
    empty_message: &'a str,
    record_url: Option<&'a Closure<String>>,
}

impl TableBody<'_> {
    fn render(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let Self {
            columns,
            rows,
            density,
            striped,
            empty_message,
            record_url,
        } = *self;
        if rows.is_empty() {
            sink.render(view! {
                <p class="kxed-table-widget-empty">{empty_message}</p>
            });
            return;
        }
        let striped_attr = striped.then_some("true");
        // 整行点击的脚本与样式认主表格的类名，只有声明了链接才带上。
        let linked = record_url.is_some();
        let title = columns.iter().position(|col| col.record_title).unwrap_or(0);
        let body_class = linked.then_some(ElementKind::TABLE_BODY.default_classes());
        let row_class = linked.then_some(ElementKind::TABLE_ROW.default_classes());
        let cell_class = if linked {
            "kxed-table-widget-td kxed-table-cell"
        } else {
            "kxed-table-widget-td"
        };
        sink.render(view! {
            <div class="kxed-table-widget-scroll">
                <table
                    class="kxed-table-widget"
                    data-density={density.as_str()}
                    data-stack="narrow"
                    data-striped=striped_attr
                >
                    <thead>
                        <tr>
                            @for (idx, col) in columns.iter().enumerate() key=idx {
                                <th class="kxed-table-widget-th" data-align={col.align.as_str()}>
                                    {&col.label}
                                </th>
                            }
                        </tr>
                    </thead>
                    <tbody class={body_class}>
                        @for (row_idx, row) in rows.iter().enumerate() key=row_idx {
                            <tr class={row_class}>
                                @for (col_idx, col) in columns.iter().enumerate() key=col_idx {
                                    {Lazy::new(|s: &mut RenderSink<'_>| {
                                        let attrs = AttrBag::new()
                                            .class(cell_class)
                                            .data("align", col.align.as_str())
                                            .data("label", col.label.as_str());
                                        let row_header = linked && col_idx == title;
                                        let content = Lazy::new(|inner: &mut RenderSink<'_>| {
                                            let link = row_header
                                                .then(|| row_link(record_url, &ctx.for_record(row)));
                                            let entry = link.as_ref().map(|link| (link, row_idx + 1));
                                            col.render_cell(row, ctx, entry, inner);
                                        });
                                        write_cell(row_header, attrs, content, s);
                                    })}
                                }
                            </tr>
                        }
                    </tbody>
                </table>
            </div>
        });
        if linked {
            crate::sdui::bundles::push_table_grid(sink);
        }
    }
}
