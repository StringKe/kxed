//! 日期列：把日期取值渲染成 `<time>`。schema 层不解析日期也不带区域设置与时区库，
//! 人读文本由调用方的闭包给出，机器读值留在 `datetime` 属性里；按查看者时区显示由浏览器 runtime 换算。

use super::builders::{column_builders, column_link_builders};
use super::chrome::Column;
use super::prepared::PreparedColumn;
use super::TableColumn;
use crate::schema::{Closure, ElementKind, IntoClosure};
use crate::{Html, HtmlTime, ToHtml};

/// 日期列。`format_state_using` 给人读文本，`datetime` 给机器读值；
/// 两者都不设置时取值原样进 `datetime`，ISO 8601 取值的展示文本改写成 `YYYY-MM-DD HH:mm:ss`。
pub struct DateColumn {
    column: Column,
    text: Option<Closure<String>>,
    datetime: Option<Closure<String>>,
    date_only: bool,
    viewer_time_zone: bool,
}

impl DateColumn {
    pub fn make(name: impl Into<String>) -> Self {
        Self {
            column: Column::new(name, ElementKind::TABLE_CELL),
            text: None,
            datetime: None,
            date_only: false,
            viewer_time_zone: false,
        }
    }

    /// 按查看者的时区显示：服务端照常写 UTC 文本，浏览器 runtime 把带 `Z` 或时差的 `datetime` 换算成本地时间，
    /// 不带时区的取值与 JS 未执行时保留 UTC 文本。`format_state_using` 给出的文本是产品自己的写法，不换算。
    pub fn viewer_time_zone(mut self) -> Self {
        self.viewer_time_zone = true;
        self
    }

    /// 人读文本。闭包上下文以整条记录为求值根，本地化与时区换算由产品在这里完成。
    pub fn format_state_using(mut self, text: impl IntoClosure<String>) -> Self {
        self.text = Some(text.into_closure());
        self
    }

    /// `datetime` 属性的机器读值，默认是记录原文；与 `TimelineItem::datetime` 同签名。
    pub fn datetime(mut self, datetime: impl IntoClosure<String>) -> Self {
        self.datetime = Some(datetime.into_closure());
        self
    }

    /// 只显示 ISO 8601 取值里的日期部分。它是纯字符串裁剪，不解析日期也不换算时区，
    /// 因此不含 `T` 的取值原样通过，`datetime` 属性始终保留完整原文。
    pub fn date_only(mut self) -> Self {
        self.date_only = true;
        self
    }
}

impl TableColumn for DateColumn {
    fn column(&self) -> &Column {
        &self.column
    }

    fn cell(&self, cell: &PreparedColumn<'_>) -> Html {
        let state = cell.state();
        if state.is_empty() && self.text.is_none() {
            return cell.decorated(Html::text(&cell.display_text()));
        }
        let raw = match &self.text {
            Some(text) => text.get(cell.ctx()),
            None if self.date_only => split_date(&state).to_string(),
            None => standard_date_time(&state),
        };
        let machine = match &self.datetime {
            Some(datetime) => datetime.get(cell.ctx()),
            None => state,
        };
        let localized = self.viewer_time_zone && self.text.is_none() && !machine.is_empty();
        let mut element = HtmlTime::new();
        // 空 datetime 属性不是合法的日期串，缺值时只留文本。
        if !machine.is_empty() {
            element = element.datetime(machine);
        }
        if !localized {
            let body = element
                .child(Html::text(&cell.decorated_text(&raw)))
                .to_html();
            return cell.decorated(body);
        }
        // runtime 改写整个 `<time>` 的文字，前后缀因此放在它外面。
        let style = if self.date_only { "date" } else { "datetime" };
        let time = element
            .data("livecell-local-time", style)
            .child(Html::text(&raw))
            .to_html();
        let column = cell.column();
        let affix = |slot: &Option<Closure<String>>| {
            slot.as_ref().map(|text| Html::text(&text.get(cell.ctx())))
        };
        let parts = affix(&column.prefix)
            .into_iter()
            .chain([time])
            .chain(affix(&column.suffix));
        cell.decorated(Html::fragment(parts))
    }
}

/// ISO 8601 的日期与时间以 `T` 分隔。空格分隔的变体同样常见，两个分隔符都认。
fn split_date(state: &str) -> &str {
    match state.split_once(['T', ' ']) {
        Some((date, _)) => date,
        None => state,
    }
}

/// ISO 8601 日期时间改写成 Ant 数据格式的 `YYYY-MM-DD HH:mm:ss`：`T` 换成空格、去掉小数秒。
/// 不换算时区，时区标记原样跟在后面，`Z` 写成 `UTC`；不是这种形状的取值原样返回。
fn standard_date_time(state: &str) -> String {
    let Some((date, rest)) = state.split_once('T') else {
        return state.to_string();
    };
    let bytes = date.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' || rest.is_empty() {
        return state.to_string();
    }
    let (time, zone) = rest.split_at(rest.find(['Z', 'z', '+', '-']).unwrap_or(rest.len()));
    let time = time.split_once('.').map_or(time, |(whole, _)| whole);
    match zone {
        "" => format!("{date} {time}"),
        "Z" | "z" => format!("{date} {time} UTC"),
        offset => format!("{date} {time} {offset}"),
    }
}

column_builders!(DateColumn);
column_link_builders!(DateColumn);
