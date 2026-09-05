//! 日期列：把日期取值渲染成 `<time>`。schema 层不解析日期也不带区域设置与时区库，
//! 人读文本由调用方的闭包给出，机器读值留在 `datetime` 属性里。

use super::builders::{column_builders, column_link_builders};
use super::chrome::Column;
use super::prepared::PreparedColumn;
use super::TableColumn;
use crate::schema::{Closure, ElementKind, IntoClosure};
use crate::{Html, HtmlTime, ToHtml};

/// 日期列。`format_state_using` 给人读文本，`datetime_using` 给机器读值；
/// 两者都不设置时取值原样进 `datetime`，展示文本走列的通用装饰。
pub struct DateColumn {
    column: Column,
    text: Option<Closure<String>>,
    datetime: Option<Closure<String>>,
    date_only: bool,
}

impl DateColumn {
    pub fn make(name: impl Into<String>) -> Self {
        Self {
            column: Column::new(name, ElementKind::TABLE_CELL),
            text: None,
            datetime: None,
            date_only: false,
        }
    }

    /// 人读文本。闭包上下文以整条记录为求值根，本地化与时区换算由产品在这里完成。
    pub fn format_state_using(mut self, text: impl IntoClosure<String>) -> Self {
        self.text = Some(text.into_closure());
        self
    }

    /// `datetime` 属性的机器读值，默认是记录原文。
    pub fn datetime_using(mut self, datetime: impl IntoClosure<String>) -> Self {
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
            None => state.clone(),
        };
        let machine = match &self.datetime {
            Some(datetime) => datetime.get(cell.ctx()),
            None => state,
        };
        let mut element = HtmlTime::new();
        // 空 datetime 属性不是合法的日期串，缺值时只留文本。
        if !machine.is_empty() {
            element = element.datetime(machine);
        }
        let body = element
            .child(Html::text(&cell.decorated_text(&raw)))
            .to_html();
        cell.decorated(body)
    }
}

/// ISO 8601 的日期与时间以 `T` 分隔。空格分隔的变体同样常见，两个分隔符都认。
fn split_date(state: &str) -> &str {
    match state.split_once(['T', ' ']) {
        Some((date, _)) => date,
        None => state,
    }
}

column_builders!(DateColumn);
column_link_builders!(DateColumn);
