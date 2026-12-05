//! 一等公民 `TableWidget`：实现 `DashboardWidget` 与 `Widget`，支持基于任意内存数组/聚合查询结果渲染表格卡片，零 Model 强绑定。

use super::{DashboardFilters, DashboardWidget, WidgetData};
use crate::fly::panel::PanelDefaults;
use crate::fly::ResourceError;
use crate::i18n::Locale;
use crate::sdui::elements::{
    HtmlDiv, HtmlP, HtmlTable, HtmlTbody, HtmlTd, HtmlTh, HtmlThead, HtmlTr, ToHtml,
};
use crate::sdui::schema::ClosureCtx;
use crate::sdui::table::column::{render_bool_badge, render_empty_cell};
use crate::sdui::table::TableDensity;
use crate::sdui::{ComponentFuture, Html, Viewer, Widget, WidgetChrome};
use serde::Serialize;
use serde_json::Value;
use std::future::Future;
use std::sync::Arc;

/// 表格卡片列的文本对齐方式。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TableWidgetAlign {
    #[default]
    Left,
    Center,
    Right,
}

impl TableWidgetAlign {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Center => "center",
            Self::Right => "right",
        }
    }
}

type CellFormatter = Arc<dyn Fn(&Value) -> String + Send + Sync>;

/// `TableWidget` 的一列声明。
#[derive(Clone)]
pub struct TableWidgetColumn {
    key: String,
    label: String,
    align: TableWidgetAlign,
    formatter: Option<CellFormatter>,
}

impl TableWidgetColumn {
    pub fn make(key: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            label: label.into(),
            align: TableWidgetAlign::Left,
            formatter: None,
        }
    }

    pub fn align(mut self, align: TableWidgetAlign) -> Self {
        self.align = align;
        self
    }

    pub fn align_center(self) -> Self {
        self.align(TableWidgetAlign::Center)
    }
    pub fn align_right(self) -> Self {
        self.align(TableWidgetAlign::Right)
    }
    pub fn format(mut self, formatter: impl Fn(&Value) -> String + Send + Sync + 'static) -> Self {
        self.formatter = Some(Arc::new(formatter));
        self
    }

    fn render_cell(&self, row: &Value, locale: &Locale) -> Html {
        let cell = row.get(&self.key).unwrap_or(&Value::Null);
        if let Some(formatter) = &self.formatter {
            return Html::text(&formatter(cell));
        }
        match cell {
            Value::Bool(flag) => render_bool_badge(*flag, locale),
            Value::Null => render_empty_cell(),
            Value::String(s) => Html::text(s),
            other => Html::text(&other.to_string()),
        }
    }
}

type TableLoader = Arc<
    dyn Fn(
            &Viewer,
            &DashboardFilters,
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
}

impl Widget for TableCard {
    fn chrome(&self) -> &WidgetChrome {
        &self.chrome
    }

    fn body(&self, ctx: &ClosureCtx<'_>) -> Html {
        render_table_body(
            &self.columns,
            &self.rows,
            self.density,
            self.striped,
            &self.empty_message,
            ctx.locale(),
        )
    }
}

/// 一等公民表格卡片：既可直接作为 `DashboardWidget` 异步取数，也可直接装入 `PageSchema` 渲染内存聚合数组。
pub struct TableWidget {
    chrome: WidgetChrome,
    heading: String,
    description: Option<String>,
    column_span: u8,
    columns: Vec<TableWidgetColumn>,
    rows: Vec<Value>,
    density: Option<TableDensity>,
    striped: bool,
    empty_message: String,
    loader: Option<TableLoader>,
}

const DEFAULT_SPAN: u8 = 12;

impl TableWidget {
    pub fn make(heading: impl Into<String>) -> Self {
        let heading = heading.into();
        let chrome = WidgetChrome::new()
            .heading(heading.clone())
            .column_span(DEFAULT_SPAN);
        Self {
            chrome,
            heading,
            description: None,
            column_span: DEFAULT_SPAN,
            columns: Vec::new(),
            rows: Vec::new(),
            density: None,
            striped: false,
            empty_message: "No records".to_owned(),
            loader: None,
        }
    }
    pub fn description(mut self, description: impl Into<String>) -> Self {
        let description = description.into();
        self.chrome = self.chrome.description(description.clone());
        self.description = Some(description);
        self
    }
    pub fn column_span(mut self, span: u8) -> Self {
        self.column_span = span;
        self.chrome = self.chrome.column_span(span);
        self
    }
    pub fn extra(mut self, extra: Html) -> Self {
        self.chrome = self.chrome.extra(extra);
        self
    }
    pub fn footer(mut self, footer: Html) -> Self {
        self.chrome = self.chrome.footer(footer);
        self
    }
    pub fn column(self, key: impl Into<String>, label: impl Into<String>) -> Self {
        self.column_with(TableWidgetColumn::make(key, label))
    }
    pub fn column_with(mut self, column: TableWidgetColumn) -> Self {
        self.columns.push(column);
        self
    }
    pub fn density(mut self, density: TableDensity) -> Self {
        self.density = Some(density);
        self
    }
    pub fn striped(mut self) -> Self {
        self.striped = true;
        self
    }
    pub fn empty_message(mut self, message: impl Into<String>) -> Self {
        self.empty_message = message.into();
        self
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
        self.loader = Some(Arc::new(move |viewer, _| Box::pin(loader(viewer.clone()))));
        self
    }

    pub fn load_with_filters<F, Fut>(mut self, loader: F) -> Self
    where
        F: Fn(Viewer, DashboardFilters) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<WidgetData<Vec<Value>>, ResourceError>> + Send + 'static,
    {
        self.loader = Some(Arc::new(move |viewer, filters| {
            Box::pin(loader(viewer.clone(), filters.clone()))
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

    fn body(&self, ctx: &ClosureCtx<'_>) -> Html {
        render_table_body(
            &self.columns,
            &self.rows,
            self.effective_density(),
            self.striped,
            &self.empty_message,
            ctx.locale(),
        )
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
        if let Some(loader) = &self.loader {
            return loader(viewer, filters).await;
        }
        if self.rows.is_empty() {
            Ok(WidgetData::empty())
        } else {
            Ok(WidgetData::new(self.rows.clone()))
        }
    }

    fn build(&self, data: Option<&Self::Data>) -> Self::Widget {
        let rows = data.cloned().unwrap_or_else(|| self.rows.clone());
        let mut chrome = WidgetChrome::new()
            .heading(self.heading.clone())
            .column_span(self.column_span);
        if let Some(description) = &self.description {
            chrome = chrome.description(description.clone());
        }
        TableCard {
            chrome,
            columns: self.columns.clone(),
            rows,
            density: self.effective_density(),
            striped: self.striped,
            empty_message: self.empty_message.clone(),
        }
    }
}

fn render_table_body(
    columns: &[TableWidgetColumn],
    rows: &[Value],
    density: TableDensity,
    striped: bool,
    empty_message: &str,
    locale: &Locale,
) -> Html {
    if rows.is_empty() {
        return HtmlP::new()
            .class("kxed-table-widget-empty")
            .child(Html::text(empty_message))
            .to_html();
    }
    let header_cells = columns.iter().map(|col| {
        HtmlTh::new()
            .class("kxed-table-widget-th")
            .data("align", col.align.as_str())
            .child(Html::text(&col.label))
            .to_html()
    });
    let body_rows = rows.iter().map(|row| {
        let cells = columns.iter().map(|col| {
            HtmlTd::new()
                .class("kxed-table-widget-td")
                .data("align", col.align.as_str())
                .child(col.render_cell(row, locale))
                .to_html()
        });
        HtmlTr::new().children(cells).to_html()
    });
    let mut table = HtmlTable::new()
        .class("kxed-table-widget")
        .data("density", density.as_str())
        .child(HtmlThead::new().child(HtmlTr::new().children(header_cells)))
        .child(HtmlTbody::new().children(body_rows));
    if striped {
        table = table.data("striped", "true");
    }
    HtmlDiv::new()
        .class("kxed-table-widget-scroll")
        .child(table)
        .to_html()
}
