//! 图表的等价数据表：折叠在图形下方，读屏与键盘用户由此读数据、触发下钻。

use super::number_format::{SeriesFormat, series_list};
use crate::sdui::schema::ClosureCtx;
use crate::sdui::{RenderSink, i18n, icons, push_style};
use serde_json::{Map, Value, json};

/// shortcut: 超出的行不进表格，图形仍画全部数据；常见数据量超过它时改为分页。
const MAX_ROWS: usize = 500;

pub(crate) struct DataRow {
    pub(crate) item: String,
    pub(crate) group: String,
    pub(crate) value: String,
    /// 下钻时回传的参数，与点击图形时驱动发出的一致。
    pub(crate) params: Value,
}

pub(crate) struct DataTable {
    /// 中间一列的表头词条。
    pub(crate) group_key: &'static str,
    pub(crate) rows: Vec<DataRow>,
}

pub(crate) struct Drill<'a> {
    pub(crate) action: &'a str,
    pub(crate) island: &'a str,
    pub(crate) kind: &'a str,
}

impl DataTable {
    /// 图表容器的概述；没有数据行时不输出。
    pub(crate) fn summary(&self, ctx: &ClosureCtx<'_>) -> Option<String> {
        (!self.rows.is_empty())
            .then(|| i18n::count(ctx, "sdui-chart-data-summary", self.rows.len()))
    }

    pub(crate) fn render(
        &self,
        caption: &str,
        drill: Option<&Drill<'_>>,
        ctx: &ClosureCtx<'_>,
        sink: &mut RenderSink<'_>,
    ) {
        if self.rows.is_empty() {
            return;
        }
        let rows = &self.rows[..self.rows.len().min(MAX_ROWS)];
        let grouped = rows.iter().any(|row| !row.group.is_empty());
        let note = (self.rows.len() > MAX_ROWS)
            .then(|| i18n::count(ctx, "sdui-chart-data-truncated", MAX_ROWS));
        let action = drill.map(|drill| drill.action);
        let metadata =
            drill.map(|drill| json!({ "island": drill.island, "kind": drill.kind }).to_string());
        sink.render(crate::view! {
            <details class="kxed-chart-data">
                <summary>{icons::chevron_right()} {ctx.sdui("sdui-chart-data")}</summary>
                <div class="kxed-chart-data-scroll" role="region" aria-label={caption} tabindex="0">
                    <table class="kxed-chart-data-table">
                        <caption class="kxed-sr-only">{caption}</caption>
                        <thead>
                            <tr>
                                <th scope="col">{ctx.sdui("sdui-chart-item")}</th>
                                @if grouped {
                                    <th scope="col">{ctx.sdui(self.group_key)}</th>
                                }
                                <th scope="col">{ctx.sdui("sdui-chart-value")}</th>
                            </tr>
                        </thead>
                        <tbody>
                            @for (index, row) in rows.iter().enumerate() key=index {
                                <tr>
                                    <th scope="row">
                                        @if action.is_some() {
                                            <button
                                                type="button"
                                                class="kxed-chart-drill"
                                                aria-label={drill_name(row)}
                                                data-livecell-click={action}
                                                data-livecell-params={json!([row.params]).to_string()}
                                                data-livecell-metadata={metadata.as_deref()}
                                            >
                                                {&row.item}
                                            </button>
                                        }
                                        @if action.is_none() {
                                            {&row.item}
                                        }
                                    </th>
                                    @if grouped {
                                        <td>{&row.group}</td>
                                    }
                                    <td>{&row.value}</td>
                                </tr>
                            }
                        </tbody>
                    </table>
                </div>
                @if let Some(note) = &note {
                    <p class="kxed-chart-data-note">{note}</p>
                }
            </details>
        });
        push_style(sink, crate::sdui::style!(file: "assets/chart.css"));
    }
}

/// 同一项目在多个系列里重名，按钮名称要带上系列与数值。
fn drill_name(row: &DataRow) -> String {
    [&row.item, &row.group, &row.value]
        .into_iter()
        .filter(|part| !part.is_empty())
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(", ")
}

fn text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Number(number) => number.as_f64().map(|n| n.to_string()).unwrap_or_default(),
        Value::Array(items) => items.iter().map(text).collect::<Vec<_>>().join(", "),
        _ => String::new(),
    }
}

/// 数组取值只格式化数值那一位，坐标与权重照原样；箱线与 K 线的每一位都是数值。
fn formatted(value: &Value, format: Option<&SeriesFormat>, every: bool) -> String {
    let Some((format, at)) = format else {
        return text(value);
    };
    let number = |value: &Value| {
        value
            .as_f64()
            .map_or_else(|| text(value), |n| format.text(n))
    };
    let Value::Array(items) = value else {
        return number(value);
    };
    let shown = |(index, item)| {
        if every || index == *at {
            number(item)
        } else {
            text(item)
        }
    };
    let parts: Vec<String> = items.iter().enumerate().map(shown).collect();
    parts.join(", ")
}

/// 从最终的 ECharts 选项取数，`option_patch` 与原始选项里的数据一并算在内。
pub(super) fn from_option(
    option: &Value,
    meta: &Map<String, Value>,
    formats: &[Option<SeriesFormat>],
    drill: bool,
) -> DataTable {
    let mut rows = Vec::new();
    for (entry, format) in series_list(option).into_iter().zip(formats) {
        let format = format.as_ref();
        if entry["type"] == "sankey" {
            sankey_rows(entry, meta, format, drill, &mut rows);
        } else {
            series_rows(option, entry, meta, format, &mut rows);
        }
    }
    DataTable {
        group_key: "sdui-chart-series",
        rows,
    }
}

fn categories<'a>(option: &'a Value, axis: &str) -> Option<&'a Vec<Value>> {
    let axis = &option[axis];
    axis.get(0).unwrap_or(axis)["data"].as_array()
}

fn category(list: Option<&Vec<Value>>, index: Option<usize>) -> Option<String> {
    let item = list?.get(index?)?;
    Some(text(item.get("value").unwrap_or(item)))
}

fn series_rows(
    option: &Value,
    series: &Value,
    meta: &Map<String, Value>,
    format: Option<&SeriesFormat>,
    rows: &mut Vec<DataRow>,
) {
    let Some(data) = series["data"].as_array() else {
        return;
    };
    let x = categories(option, "xAxis");
    let y = categories(option, "yAxis");
    let series_name = text(&series["name"]);
    let index_of = |value: &Value| value.as_u64().and_then(|i| usize::try_from(i).ok());
    for (index, entry) in data.iter().enumerate() {
        let value = entry.get("value").unwrap_or(entry);
        if value.is_null() {
            continue;
        }
        let parts = value.as_array().map(Vec::as_slice).unwrap_or_default();
        let mut name = entry["name"].as_str().map(str::to_string);
        let mut group = series_name.clone();
        let every = series["type"] == "boxplot" || series["type"] == "candlestick";
        let mut shown = formatted(value, format, every);
        match parts {
            [column, row, cell] if series["type"] == "heatmap" => {
                name = category(x, index_of(column));
                group = category(y, index_of(row)).unwrap_or_default();
                shown = formatted(cell, format, false);
            }
            [column, outlier] if x.is_some() => {
                name = category(x, index_of(column));
                shown = formatted(outlier, format, false);
            }
            [px, py, _]
                if series["type"] == "scatter" && !meta.contains_key("scatterBubbleMax") =>
            {
                shown = formatted(&json!([px, py]), format, false);
            }
            _ => {}
        }
        let name = name.or_else(|| category(x.or(y), Some(index)));
        rows.push(DataRow {
            params: json!({
                "seriesName": series_name,
                "name": name.as_deref().unwrap_or_default(),
                "dataIndex": index,
                "dataType": "",
                "value": value,
            }),
            item: name
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| (index + 1).to_string()),
            group,
            value: shown,
        });
    }
}

/// 连线即全部数据；节点流量由连线推出，只在能下钻时列出，让节点也能用键盘触发。
fn sankey_rows(
    series: &Value,
    meta: &Map<String, Value>,
    format: Option<&SeriesFormat>,
    drill: bool,
    rows: &mut Vec<DataRow>,
) {
    let label = |id: &str| {
        let labels = meta.get("sankeyLabels");
        let found = labels.and_then(|labels| labels[id].as_str());
        found.unwrap_or(id).to_string()
    };
    let links = series["links"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let mut push = |item: String, name: &str, index: usize, data_type: &str, value: Value| {
        rows.push(DataRow {
            item,
            group: String::new(),
            value: formatted(&value, format, false),
            params: json!({
                "seriesName": "",
                "name": name,
                "dataIndex": index,
                "dataType": data_type,
                "value": value,
            }),
        });
    };
    for (index, link) in links.iter().enumerate() {
        let (source, target) = (text(&link["source"]), text(&link["target"]));
        push(
            format!("{} -> {}", label(&source), label(&target)),
            &format!("{source} > {target}"),
            index,
            "edge",
            link["value"].clone(),
        );
    }
    if !drill {
        return;
    }
    let nodes = series["data"].as_array();
    for (index, node) in nodes.into_iter().flatten().enumerate() {
        let id = text(&node["name"]);
        let flow = |end: &str| {
            links
                .iter()
                .filter(|link| link[end] == id.as_str())
                .filter_map(|link| link["value"].as_f64())
                .sum::<f64>()
        };
        let value = json!(flow("source").max(flow("target")));
        push(label(&id), &id, index, "node", value);
    }
}
